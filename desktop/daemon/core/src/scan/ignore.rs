//! Gitignore-style matcher used by the scan, the watcher and the inbound gate.
//! Lines follow gitignore syntax and order. The system patterns
//! ([`crate::config::folders::SYSTEM_IGNORE_PATTERNS`]) always skip; the
//! account-wide list, the include list of a [`FolderMode::Only`] folder and the
//! folder's skip list are layers a path must pass all of. The walk
//! ([`Ignorer::judge`]) and [`Ignorer::is_ignored_path`] always agree.

use syncden_ipc_contract::folders::FolderMode;

use crate::config::folders::SYSTEM_IGNORE_PATTERNS;

/// A folder's own rules, as its settings document holds them: the skip list
/// and, in [`FolderMode::Only`], the include list it applies inside.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FolderRules {
    pub mode: FolderMode,
    /// What to sync, in `only` mode. Kept in `except` mode too, so switching
    /// back to `only` finds it again.
    pub include: Vec<String>,
    /// What to skip, in either mode.
    pub ignore: Vec<String>,
}

/// The rules of a folder that has none: everything syncs.
pub static NO_RULES: FolderRules = FolderRules {
    mode: FolderMode::Except,
    include: Vec::new(),
    ignore: Vec::new(),
};

impl FolderRules {
    /// The rules of an `except` folder that skips `ignore`.
    #[cfg(test)]
    #[must_use]
    pub fn skipping(ignore: Vec<String>) -> Self {
        Self {
            ignore,
            ..Self::default()
        }
    }

    /// Whether the include list names something to sync: a line that is not
    /// a `!` line. A list of `!` lines only would bring back nothing.
    #[must_use]
    pub fn includes_something(&self) -> bool {
        self.include.iter().any(|line| !line.starts_with('!'))
    }

    /// The include list as skip lines of its own layer: none in `except` mode.
    /// In `only` mode, `*`, then each `name` as `!name` plus its contents and
    /// each `!name` as `name`.
    #[must_use]
    pub fn allow_lines(&self) -> Vec<String> {
        if self.mode == FolderMode::Except {
            return Vec::new();
        }
        let mut lines = vec!["*".to_owned()];
        for line in &self.include {
            if let Some(except) = line.strip_prefix('!') {
                let literal =
                    except.starts_with(['!', '#']) || except.starts_with(char::is_whitespace);
                lines.push(if literal {
                    format!("\\{except}")
                } else {
                    except.to_owned()
                });
                continue;
            }
            lines.push(format!("!{line}"));
            if let Some(contents) = contents_of(line) {
                lines.push(contents);
            }
        }
        lines
    }
}

/// The `!` line bringing back everything inside a directory the include line
/// `line` matches, or `None` when a trailing `**` already reaches inside.
fn contents_of(line: &str) -> Option<String> {
    let (name, dir_only) = match line.strip_suffix('/') {
        Some(name) => (name, true),
        None => (line, false),
    };
    if let Some(above) = name
        .strip_suffix("**")
        .filter(|above| above.is_empty() || above.ends_with('/'))
    {
        return dir_only.then(|| format!("!{above}*/**"));
    }
    let anchored = name.contains('/');
    Some(if anchored {
        format!("!{name}/**")
    } else {
        format!("!**/{name}/**")
    })
}

/// The compiled ignore rules of one folder. Construct once per folder and
/// reuse across the walk and the watcher.
#[derive(Debug, Clone, Default)]
pub struct Ignorer {
    system: Vec<Rule>,
    /// The user's layers, in [`USER_LAYERS`] order: the account-wide lines,
    /// the folder's include list as [`FolderRules::allow_lines`] (empty in
    /// `except` mode) and the folder's skip list.
    user: [Vec<Rule>; USER_LAYERS],
}

/// How many user layers an [`Ignorer`] judges: global, include, skip.
const USER_LAYERS: usize = 3;

/// What the rules decide for one path.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// The path syncs.
    Included,
    /// The path is skipped, and so is everything beneath it.
    Pruned,
    /// The directory is skipped, but a later `!` line could bring back
    /// something beneath it: the walk goes in, and the directory itself never
    /// becomes a row.
    Descended,
}

impl Verdict {
    /// Whether the path itself is skipped.
    #[must_use]
    pub fn is_ignored(self) -> bool {
        self != Self::Included
    }

    /// The verdict of two layers together: pruned when either prunes,
    /// included only when both include, descended otherwise.
    fn and(self, other: Self) -> Self {
        match (self, other) {
            (Self::Pruned, _) | (_, Self::Pruned) => Self::Pruned,
            (Self::Included, Self::Included) => Self::Included,
            _ => Self::Descended,
        }
    }
}

/// What a directory hands down to the entries inside it: per layer, the
/// highest line that skips it or a directory above it. Each entry's verdict
/// reads it instead of matching every directory above the entry again.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Inherited {
    covering: [Option<usize>; USER_LAYERS],
}

impl Ignorer {
    /// An ignorer with `patterns` as its skip layer and no other.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn new(patterns: &[&str]) -> Self {
        Self {
            system: Vec::new(),
            user: [Vec::new(), Vec::new(), compile_all(patterns)],
        }
    }

    /// The ignorer a folder runs with: the system layer, then the
    /// account-wide lines, the folder's include list
    /// ([`FolderRules::allow_lines`]) and its skip list, each a layer of its
    /// own with every line kept in order.
    #[must_use]
    pub fn effective(global: &[String], folder: &FolderRules) -> Self {
        Self {
            system: system_rules(),
            user: [
                compile_all(global),
                compile_all(folder.allow_lines()),
                compile_all(&folder.ignore),
            ],
        }
    }

    /// The ignorer of a folder that has no user lines: the system layer only.
    #[must_use]
    pub fn system_only() -> Self {
        Self {
            system: system_rules(),
            ..Self::default()
        }
    }

    /// This ignorer without its system layer: what the user's own lines skip.
    /// A system-hidden path is not one the user ignores.
    #[must_use]
    pub fn user_only(&self) -> Self {
        Self {
            system: Vec::new(),
            ..self.clone()
        }
    }

    /// The verdict for the entry `rel` (forward-slash separated, `is_dir` its
    /// kind), whose directory handed down `parent`, and what the entry hands
    /// down to its own entries when it is a directory. The walk's step: one
    /// pass over the rules per entry. The empty path and `"."` are included.
    #[must_use]
    pub fn judge(&self, parent: Inherited, rel: &str, is_dir: bool) -> (Verdict, Inherited) {
        if rel.is_empty() || rel == "." {
            return (Verdict::Included, parent);
        }
        let parts: Vec<&str> = rel.split('/').collect();
        if self.system.iter().any(|rule| rule.matches(&parts, is_dir)) {
            return (Verdict::Pruned, parent);
        }
        let mut verdict = Verdict::Included;
        let mut covering = [None; USER_LAYERS];
        for (layer, rules) in self.user.iter().enumerate() {
            let (layer_verdict, layer_covering) =
                judge_layer(rules, parent.covering[layer], &parts, is_dir);
            verdict = verdict.and(layer_verdict);
            covering[layer] = layer_covering;
        }
        (verdict, Inherited { covering })
    }

    /// What the directory `dir_rel` hands down to its entries, judged from the
    /// folder root, or `None` when it is pruned: nothing beneath it is ever
    /// walked. The start of a walk that begins below the root.
    #[must_use]
    pub fn state_of_dir(&self, dir_rel: &str) -> Option<Inherited> {
        let mut state = Inherited::default();
        if dir_rel.is_empty() {
            return Some(state);
        }
        for end in ancestor_ends(dir_rel).chain(std::iter::once(dir_rel.len())) {
            let (verdict, next) = self.judge(state, &dir_rel[..end], true);
            if verdict == Verdict::Pruned {
                return None;
            }
            state = next;
        }
        Some(state)
    }

    /// The verdict for `relative_path`, judged from the folder root through
    /// each directory above it exactly as the walk does, so it is the walk's
    /// own answer: a path beneath a pruned directory is pruned.
    #[must_use]
    pub fn verdict(&self, relative_path: &str, is_dir: bool) -> Verdict {
        let mut state = Inherited::default();
        for end in ancestor_ends(relative_path) {
            let (verdict, next) = self.judge(state, &relative_path[..end], true);
            if verdict == Verdict::Pruned {
                return Verdict::Pruned;
            }
            state = next;
        }
        self.judge(state, relative_path, is_dir).0
    }

    /// Whether `relative_path` is skipped: the walk-equivalent check every
    /// site outside the walk uses (the inbound gate, the watcher, the cleanup
    /// and restore of ignored rows, the deletion diff), so none of them tracks
    /// or pulls a path the walk would not see.
    #[must_use]
    pub fn is_ignored_path(&self, relative_path: &str, is_dir: bool) -> bool {
        self.verdict(relative_path, is_dir).is_ignored()
    }
}

/// One layer's verdict for the entry whose components are `parts`, and the
/// covering line it hands down. The highest matching line decides; a skipped
/// directory is descended only when a later `!` line could match beneath it.
fn judge_layer(
    rules: &[Rule],
    covering: Option<usize>,
    parts: &[&str],
    is_dir: bool,
) -> (Verdict, Option<usize>) {
    // A lower positive line on the entry never replaces what a directory
    // handed down.
    let mut covering = covering;
    let mut negated = None;
    for (line, rule) in rules.iter().enumerate() {
        if rule.matches(parts, is_dir) {
            if rule.negated {
                negated = Some(line);
            } else {
                covering = covering.max(Some(line));
            }
        }
    }
    let verdict = match covering {
        None => Verdict::Included,
        Some(skip) if negated.is_some_and(|keep| keep > skip) => Verdict::Included,
        Some(skip) => {
            if is_dir
                && rules[skip + 1..]
                    .iter()
                    .any(|rule| rule.negated && rule.could_match_below(parts))
            {
                Verdict::Descended
            } else {
                Verdict::Pruned
            }
        }
    };
    (verdict, covering)
}

fn compile_all<S: AsRef<str>>(lines: impl IntoIterator<Item = S>) -> Vec<Rule> {
    lines
        .into_iter()
        .filter_map(|line| Rule::compile(line.as_ref()))
        .collect()
}

/// The byte offsets ending each directory above `rel`: `a/b/c` gives the ends
/// of `a` and `a/b`.
fn ancestor_ends(rel: &str) -> impl Iterator<Item = usize> + '_ {
    rel.match_indices('/').map(|(at, _)| at)
}

fn system_rules() -> Vec<Rule> {
    compile_all(SYSTEM_IGNORE_PATTERNS)
}

/// A pattern line as it is stored: the leading whitespace trimmed, and the
/// trailing whitespace trimmed up to a space a backslash keeps.
#[must_use]
pub fn trim_pattern(raw: &str) -> &str {
    let line = raw.trim_start();
    let mut end = line.len();
    while let Some(last) = line[..end].chars().next_back() {
        if !last.is_whitespace() {
            break;
        }
        let before = end - last.len_utf8();
        if ends_with_escape(&line[..before]) {
            break;
        }
        end = before;
    }
    &line[..end]
}

/// Whether `text` ends with a `\` that escapes what follows it: an odd run of
/// backslashes, since `\\` is one escaped backslash.
fn ends_with_escape(text: &str) -> bool {
    text.chars().rev().take_while(|c| *c == '\\').count() % 2 == 1
}

/// Whether `raw` is a line the matcher can use: not blank, not a `#`
/// comment, and naming something once its `!` and its `/`s are read (a bare
/// `!`, a lone `/` and a dangling `\` name nothing).
#[must_use]
pub fn compiles(raw: &str) -> bool {
    Rule::compile(raw).is_some()
}

/// One compiled pattern line.
#[derive(Debug, Clone)]
struct Rule {
    /// A `!` line: it brings back what it matches.
    negated: bool,
    /// A trailing `/`: it matches directories only.
    dir_only: bool,
    /// A leading or middle `/`: matched from the folder root, segment by
    /// segment. Otherwise its one segment is matched against the entry's name.
    anchored: bool,
    segments: Vec<Segment>,
}

/// One `/`-separated part of a pattern.
#[derive(Debug, Clone)]
enum Segment {
    /// `**`: zero or more directories, or everything inside when it ends the
    /// pattern.
    AnyDirs,
    /// A glob over one path component.
    Glob(Vec<char>),
}

impl Rule {
    /// The rule a line holds, or `None` for a line that matches nothing: a
    /// blank line, a `#` line, a bare `!` or `/`.
    fn compile(raw: &str) -> Option<Self> {
        let line = trim_pattern(raw);
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (negated, line) = match line.strip_prefix('!') {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let (dir_only, line) = match line.strip_suffix('/') {
            Some(rest) => (true, rest),
            None => (false, line),
        };
        let (anchored, line) = match line.strip_prefix('/') {
            Some(rest) => (true, rest),
            None => (line.contains('/'), line),
        };
        // A trailing backslash escapes nothing, so the line matches nothing.
        if line.is_empty() || ends_with_escape(line) {
            return None;
        }
        let segments = if anchored {
            line.split('/')
                .map(|part| {
                    if part == "**" {
                        Segment::AnyDirs
                    } else {
                        Segment::Glob(part.chars().collect())
                    }
                })
                .collect()
        } else {
            vec![Segment::Glob(line.chars().collect())]
        };
        Some(Self {
            negated,
            dir_only,
            anchored,
            segments,
        })
    }

    /// Whether this rule matches the entry whose path components are `parts`
    /// itself, not a directory above it.
    fn matches(&self, parts: &[&str], is_dir: bool) -> bool {
        if self.dir_only && !is_dir {
            return false;
        }
        if self.anchored {
            return match_segments(&self.segments, parts);
        }
        match (&self.segments[..], parts.last()) {
            ([Segment::Glob(glob)], Some(name)) => glob_match(glob, name),
            _ => false,
        }
    }

    /// Whether this rule could match some path beneath the directory whose
    /// components are `dir_parts`. Errs towards `true`: a wrong `true` only
    /// walks a directory in which nothing comes back.
    fn could_match_below(&self, dir_parts: &[&str]) -> bool {
        !self.anchored || prefix_viable(&self.segments, dir_parts)
    }
}

/// Match pattern segments against path segments from the root. A `**`
/// segment matches zero or more directories, except as the last segment,
/// where it matches everything inside (at least one segment: `abc/**` does not
/// match `abc` itself).
fn match_segments(pattern: &[Segment], path: &[&str]) -> bool {
    match pattern.split_first() {
        None => path.is_empty(),
        Some((Segment::AnyDirs, rest)) => {
            if rest.is_empty() {
                return !path.is_empty();
            }
            (0..=path.len()).any(|skip| match_segments(rest, &path[skip..]))
        }
        Some((Segment::Glob(glob), rest)) => match path.split_first() {
            Some((name, path_rest)) => glob_match(glob, name) && match_segments(rest, path_rest),
            None => false,
        },
    }
}

/// Whether `pattern` could match a path that starts with the directory
/// `dir` and goes at least one segment further.
fn prefix_viable(pattern: &[Segment], dir: &[&str]) -> bool {
    match pattern.split_first() {
        None => false,
        Some((Segment::AnyDirs, _)) => true,
        Some((Segment::Glob(glob), rest)) => match dir.split_first() {
            None => true,
            Some((name, dir_rest)) => glob_match(glob, name) && prefix_viable(rest, dir_rest),
        },
    }
}

/// A shell-glob matcher over one path component: `*`, `?`, `[...]` classes
/// with negation and ranges, and `\` escapes. Returns `false` on a malformed
/// pattern.
fn glob_match(pattern: &[char], name: &str) -> bool {
    let n: Vec<char> = name.chars().collect();
    match_from(pattern, 0, &n, 0)
}

/// Recursive glob match from `pi`/`ni`; `*` tries every split point.
fn match_from(p: &[char], pi: usize, n: &[char], ni: usize) -> bool {
    let mut pi = pi;
    let mut ni = ni;
    while pi < p.len() {
        match p[pi] {
            '*' => {
                while pi < p.len() && p[pi] == '*' {
                    pi += 1;
                }
                if pi == p.len() {
                    return true;
                }
                return (ni..=n.len()).any(|k| match_from(p, pi, n, k));
            }
            '?' => {
                if ni >= n.len() {
                    return false;
                }
                pi += 1;
                ni += 1;
            }
            '[' => {
                if ni >= n.len() {
                    return false;
                }
                // A non-matching or malformed class fails this position.
                match match_class(p, pi, n[ni]) {
                    Some((true, next_pi)) => {
                        pi = next_pi;
                        ni += 1;
                    }
                    _ => return false,
                }
            }
            '\\' => {
                if pi + 1 >= p.len() || ni >= n.len() || n[ni] != p[pi + 1] {
                    return false;
                }
                pi += 2;
                ni += 1;
            }
            c => {
                if ni >= n.len() || n[ni] != c {
                    return false;
                }
                pi += 1;
                ni += 1;
            }
        }
    }
    ni == n.len()
}

/// Match a `[...]` character class at `p[pi] == '['` against `ch`.
///
/// Returns `Some((matched, index_after_closing_bracket))`, or `None` for a
/// malformed (unterminated) class.
fn match_class(p: &[char], pi: usize, ch: char) -> Option<(bool, usize)> {
    let mut i = pi + 1;
    let negated = i < p.len() && (p[i] == '^' || p[i] == '!');
    if negated {
        i += 1;
    }
    let mut matched = false;
    let mut first = true;
    while i < p.len() && (p[i] != ']' || first) {
        first = false;
        // Range like `a-z`.
        if i + 2 < p.len() && p[i + 1] == '-' && p[i + 2] != ']' {
            let lo = p[i];
            let hi = p[i + 2];
            if lo <= ch && ch <= hi {
                matched = true;
            }
            i += 3;
        } else {
            if p[i] == ch {
                matched = true;
            }
            i += 1;
        }
    }
    if i >= p.len() {
        return None; // unterminated class
    }
    // p[i] == ']'
    Some((matched != negated, i + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ig(pats: &[&str]) -> Ignorer {
        Ignorer::new(pats)
    }

    fn own(pats: &[&str]) -> Vec<String> {
        pats.iter().map(|s| (*s).to_owned()).collect()
    }

    fn effective(global: &[&str], folder: &[&str]) -> Ignorer {
        Ignorer::effective(&own(global), &FolderRules::skipping(own(folder)))
    }

    /// The ignorer of a `only` folder including `include` and skipping
    /// `ignore`, under the account-wide `global`.
    fn sync_only(global: &[&str], include: &[&str], ignore: &[&str]) -> Ignorer {
        Ignorer::effective(
            &own(global),
            &FolderRules {
                mode: FolderMode::Only,
                include: own(include),
                ignore: own(ignore),
            },
        )
    }

    /// Walk `dirs` (each a directory path, parents first) and `files` from the
    /// root with [`Ignorer::judge`], as the scanner does, and assert each
    /// verdict the walk reaches equals [`Ignorer::verdict`]'s, and that every
    /// path under a pruned directory is one `verdict` calls skipped.
    fn assert_walk_agrees(ignorer: &Ignorer, dirs: &[&str], files: &[&str]) {
        let mut states: std::collections::HashMap<String, Option<Inherited>> =
            std::collections::HashMap::new();
        states.insert(String::new(), Some(Inherited::default()));
        let parent_of = |rel: &str| rel.rsplit_once('/').map_or("", |(dir, _)| dir).to_owned();
        let mut entries: Vec<(&str, bool)> = dirs.iter().map(|d| (*d, true)).collect();
        entries.extend(files.iter().map(|f| (*f, false)));
        for (rel, is_dir) in entries {
            let parent = states.get(&parent_of(rel)).copied().flatten();
            let Some(parent) = parent else {
                assert!(
                    ignorer.is_ignored_path(rel, is_dir),
                    "{rel} sits under a pruned directory, so it must be skipped"
                );
                if is_dir {
                    states.insert(rel.to_owned(), None);
                }
                continue;
            };
            let (walked, state) = ignorer.judge(parent, rel, is_dir);
            assert_eq!(walked, ignorer.verdict(rel, is_dir), "{rel}");
            if is_dir {
                states.insert(rel.to_owned(), (walked != Verdict::Pruned).then_some(state));
            }
        }
    }

    #[test]
    fn empty_and_dot_never_ignored() {
        let i = ig(&["*"]);
        assert!(!i.is_ignored_path("", false));
        assert!(!i.is_ignored_path(".", true));
    }

    #[test]
    fn blank_lines_match_nothing() {
        assert!(!ig(&[""]).is_ignored_path("a.txt", false));
        assert!(!ig(&["   "]).is_ignored_path("a.txt", false));
    }

    #[test]
    fn comment_lines_match_nothing() {
        assert!(!ig(&["# comment"]).is_ignored_path("a.txt", false));
        assert!(!ig(&["#a.txt"]).is_ignored_path("#a.txt", false));
    }

    #[test]
    fn trailing_slash_is_directory_only() {
        let i = ig(&["build/"]);
        assert!(i.is_ignored_path("build", true));
        assert!(!i.is_ignored_path("build", false));
    }

    #[test]
    fn component_pattern_matches_any_segment() {
        let i = ig(&["node_modules"]);
        assert!(i.is_ignored_path("node_modules", true));
        assert!(i.is_ignored_path("a/node_modules/b.js", false));
        assert!(!i.is_ignored_path("a/src/b.js", false));
    }

    #[test]
    fn slash_pattern_matches_full_path() {
        let i = ig(&["a/b.txt"]);
        assert!(i.is_ignored_path("a/b.txt", false));
        // As a component pattern it would have matched a deeper `b.txt`, but a
        // `/`-bearing pattern is anchored to the whole path.
        assert!(!i.is_ignored_path("x/a/b.txt", false));
        // A star inside an anchored pattern never crosses a separator.
        let star = ig(&["a/*.txt"]);
        assert!(star.is_ignored_path("a/b.txt", false));
        assert!(!star.is_ignored_path("a/x/b.txt", false));
    }

    #[test]
    fn leading_slash_anchors_to_the_root() {
        let i = ig(&["/build/"]);
        assert!(i.is_ignored_path("build", true));
        assert!(!i.is_ignored_path("x/build", true), "not at the root");
        let f = ig(&["/notes.md"]);
        assert!(f.is_ignored_path("notes.md", false));
        assert!(!f.is_ignored_path("a/notes.md", false));
    }

    #[test]
    fn leading_double_star_matches_at_any_depth() {
        let i = ig(&["**/build/"]);
        assert!(i.is_ignored_path("build", true), "zero directories");
        assert!(i.is_ignored_path("x/build", true));
        assert!(i.is_ignored_path("x/y/z/build", true));
        assert!(
            !i.is_ignored_path("x/builder", true),
            "the segment is exact"
        );
        assert!(!i.is_ignored_path("x/build", false), "directory-only");
        assert!(
            i.is_ignored_path("x/y/build/out.o", false),
            "pruned under it"
        );

        let bar = ig(&["**/foo/bar"]);
        assert!(bar.is_ignored_path("foo/bar", false));
        assert!(bar.is_ignored_path("a/b/foo/bar", false));
        assert!(
            !bar.is_ignored_path("a/foo/x/bar", false),
            "bar must sit directly under foo"
        );
    }

    #[test]
    fn middle_double_star_matches_zero_or_more_directories() {
        let i = ig(&["a/**/b"]);
        assert!(i.is_ignored_path("a/b", false));
        assert!(i.is_ignored_path("a/x/b", false));
        assert!(i.is_ignored_path("a/x/y/b", false));
        assert!(!i.is_ignored_path("x/a/b", false), "anchored at the root");
        assert!(
            !i.is_ignored_path("a/bc", false),
            "b must be the whole last segment"
        );
    }

    #[test]
    fn trailing_double_star_matches_everything_inside() {
        let i = ig(&["abc/**"]);
        assert!(i.is_ignored_path("abc/x", false));
        assert!(i.is_ignored_path("abc/x/y/z", false));
        assert!(
            !i.is_ignored_path("abc", true),
            "the directory itself is not inside"
        );
        assert!(!i.is_ignored_path("abcd/x", false));
    }

    #[test]
    fn other_consecutive_asterisks_are_a_plain_star() {
        let i = ig(&["a**b"]);
        assert!(i.is_ignored_path("axxb", false));
        assert!(
            i.is_ignored_path("dir/ab", false),
            "component pattern at any depth"
        );
        assert!(
            !i.is_ignored_path("a/b", false),
            "never crosses a separator"
        );
    }

    #[test]
    fn git_lock_rule_matches_locks_under_any_git_dir_only() {
        let i = ig(&[crate::config::folders::GIT_LOCK_PATTERN]);
        assert!(i.is_ignored_path(".git/index.lock", false));
        assert!(i.is_ignored_path(".git/refs/remotes/origin/HEAD.lock", false));
        assert!(i.is_ignored_path(".git/objects/maintenance.lock", false));
        assert!(
            i.is_ignored_path("repo/.git/config.lock", false),
            "a nested repository"
        );
        assert!(i.is_ignored_path("a/b/repo/.git/x/y.lock", false));
        assert!(
            !i.is_ignored_path("Cargo.lock", false),
            "a working-tree lock file"
        );
        assert!(!i.is_ignored_path("repo/yarn.lock", false));
        assert!(
            !i.is_ignored_path(".git/index", false),
            "the file the lock guards"
        );
        assert!(
            !i.is_ignored_path(".gitmodules.lock", false),
            "not a .git directory"
        );
        assert!(
            !i.is_ignored_path(".git", true),
            "the repository itself keeps syncing"
        );
        assert!(!i.is_ignored_path(".git/config", false));
    }

    #[test]
    fn glob_star_and_question() {
        let i = ig(&["*.tmp"]);
        assert!(i.is_ignored_path("x.tmp", false));
        assert!(i.is_ignored_path("dir/y.tmp", false));
        assert!(!i.is_ignored_path("x.txt", false));

        let q = ig(&["file?.log"]);
        assert!(q.is_ignored_path("file1.log", false));
        assert!(!q.is_ignored_path("file10.log", false));
    }

    #[test]
    fn system_pattern_syncden_tmp_glob() {
        let g = Ignorer::system_only();
        assert!(g.is_ignored_path(".syncden.abc.tmp", false));
        assert!(g.is_ignored_path("a/.syncden.abc.tmp", false));
        assert!(!g.is_ignored_path(".syncden.abc.txt", false));
    }

    #[test]
    fn char_class_and_negation() {
        let i = ig(&["[abc].txt"]);
        assert!(i.is_ignored_path("a.txt", false));
        assert!(!i.is_ignored_path("d.txt", false));

        let neg = ig(&["[!abc].txt"]);
        assert!(neg.is_ignored_path("d.txt", false));
        assert!(!neg.is_ignored_path("a.txt", false));

        let range = ig(&["[a-c].txt"]);
        assert!(range.is_ignored_path("b.txt", false));
        assert!(!range.is_ignored_path("z.txt", false));
    }

    #[test]
    fn malformed_class_does_not_match() {
        let i = ig(&["[abc"]);
        assert!(!i.is_ignored_path("a", false));
    }

    #[test]
    fn is_ignored_path_matches_files_under_a_dir_only_pattern() {
        let i = ig(&["build/"]);
        assert!(
            i.is_ignored_path("build/out.o", false),
            "ancestor dir is ignored"
        );
        assert!(i.is_ignored_path("build", true), "the dir itself");
        assert!(
            i.is_ignored_path("build/nested/deep.o", false),
            "any depth under it"
        );
        assert!(
            !i.is_ignored_path("builder/out.o", false),
            "sibling prefix not matched"
        );

        let any_depth = ig(&["**/build/"]);
        for dir in ["build", "x/build", "x/y/z/build"] {
            assert!(any_depth.is_ignored_path(dir, true), "{dir} itself");
            assert!(
                !any_depth.is_ignored_path(dir, false),
                "{dir} as a file is not a directory"
            );
            let file = format!("{dir}/out.o");
            assert!(any_depth.is_ignored_path(&file, false), "{file}: under it");
        }
        assert!(!any_depth.is_ignored_path("x/builder/keep.txt", false));
    }

    #[test]
    fn negation_reincludes_a_file_an_earlier_line_ignored() {
        let i = ig(&["*.log", "!keep.log"]);
        assert!(i.is_ignored_path("a.log", false));
        assert!(!i.is_ignored_path("keep.log", false));
        assert!(!i.is_ignored_path("logs/keep.log", false), "at any depth");
    }

    #[test]
    fn last_matching_line_decides() {
        let i = ig(&["*.log", "!keep.log", "keep.log"]);
        assert!(
            i.is_ignored_path("keep.log", false),
            "the last line skips it"
        );
        let back = ig(&["*.log", "keep.log", "!keep.log"]);
        assert!(!back.is_ignored_path("keep.log", false));
    }

    #[test]
    fn a_negation_before_a_broader_pattern_is_overridden() {
        let i = ig(&["!*.sav", "build/"]);
        assert!(i.is_ignored_path("build/x.sav", false));
        assert!(!i.is_ignored_path("x.sav", false));
    }

    /// A directory's line covers what is below it even when an earlier, lower
    /// line also matches the entry: an unrelated later `!` line that makes the
    /// walk descend into `build` changes nothing about what it keeps.
    #[test]
    fn a_directorys_line_outranks_a_lower_line_on_the_entry() {
        let i = ig(&["*", "!*.sav", "build/", "!*.cfg"]);
        assert_eq!(i.verdict("build", true), Verdict::Descended);
        assert!(
            i.is_ignored_path("build/x.sav", false),
            "build/ comes after !*.sav"
        );
        assert!(
            !i.is_ignored_path("build/y.cfg", false),
            "!*.cfg comes after build/"
        );
        assert!(!i.is_ignored_path("x.sav", false));
        assert_walk_agrees(&i, &["build"], &["build/x.sav", "build/y.cfg", "x.sav"]);
    }

    #[test]
    fn negation_reincludes_files_inside_an_ignored_directory_at_any_depth() {
        let i = ig(&["*", "!*.sav"]);
        assert!(!i.is_ignored_path("top.sav", false));
        assert!(!i.is_ignored_path("Pokemon/black.sav", false));
        assert!(!i.is_ignored_path("Zelda/saves/deep.sav", false));
        assert!(i.is_ignored_path("Pokemon/black.nds", false));
        assert_eq!(i.verdict("Pokemon", true), Verdict::Descended);
        assert_eq!(i.verdict("Zelda/saves", true), Verdict::Descended);

        let modules = ig(&["node_modules", "!keep.js"]);
        assert!(!modules.is_ignored_path("node_modules/keep.js", false));
        assert!(modules.is_ignored_path("node_modules/other.js", false));
    }

    #[test]
    fn negated_directory_does_not_reinclude_its_contents() {
        let i = ig(&["*", "!keep/"]);
        assert_eq!(i.verdict("keep", true), Verdict::Included);
        assert!(i.is_ignored_path("keep/a.txt", false));
        let contents = ig(&["*", "!keep/", "!keep/**"]);
        assert!(!contents.is_ignored_path("keep/a.txt", false));
        assert!(!contents.is_ignored_path("keep/sub/b.txt", false));
    }

    #[test]
    fn dir_only_negation_idiom_keeps_directories_and_named_files() {
        let i = ig(&["*", "!*/", "!*.sav"]);
        assert_eq!(i.verdict("Pokemon", true), Verdict::Included);
        assert_eq!(i.verdict("Zelda/saves", true), Verdict::Included);
        assert!(!i.is_ignored_path("Pokemon/black.sav", false));
        assert!(i.is_ignored_path("Pokemon/black.nds", false));
        assert!(i.is_ignored_path("top.nds", false));
    }

    #[test]
    fn ignored_directory_is_pruned_without_a_later_negation() {
        let i = ig(&["!*.sav", "build/"]);
        assert_eq!(i.verdict("build", true), Verdict::Pruned);
        let plain = ig(&["node_modules"]);
        assert_eq!(plain.verdict("a/node_modules", true), Verdict::Pruned);
    }

    #[test]
    fn ignored_directory_is_descended_when_a_later_negation_could_match() {
        let i = ig(&["build/", "!*.sav"]);
        assert_eq!(i.verdict("build", true), Verdict::Descended);
        assert_eq!(i.verdict("x/build", true), Verdict::Descended);
        assert!(!i.is_ignored_path("build/x.sav", false));
    }

    #[test]
    fn anchored_negation_descends_only_its_own_prefix() {
        let i = ig(&["*", "!saves/*.sav"]);
        assert_eq!(i.verdict("saves", true), Verdict::Descended);
        assert_eq!(i.verdict("other", true), Verdict::Pruned);
        assert!(!i.is_ignored_path("saves/a.sav", false));
        assert!(i.is_ignored_path("other/a.sav", false));
        assert!(i.is_ignored_path("saves/deep/a.sav", false), "* stops at /");

        let any_depth = ig(&["*", "!games/**/*.sav"]);
        assert_eq!(any_depth.verdict("games/x/y", true), Verdict::Descended);
        assert_eq!(any_depth.verdict("music", true), Verdict::Pruned);
        assert!(!any_depth.is_ignored_path("games/x/y/z.sav", false));
    }

    #[test]
    fn system_patterns_cannot_be_reincluded() {
        let i = effective(
            &["!*.lock", "!**/.git/**", "!.syncden-folder"],
            &["!.Trashes", "!.Trashes/**"],
        );
        assert!(i.is_ignored_path("repo/.git/index.lock", false));
        assert!(i.is_ignored_path(".syncden-folder", false));
        assert_eq!(i.verdict(".Trashes", true), Verdict::Pruned);
        assert!(i.is_ignored_path(".Trashes/501/a.txt", false));
        assert!(!i.is_ignored_path("repo/.git/config", false));
    }

    #[test]
    fn a_folder_line_cannot_bring_back_what_the_global_list_skips() {
        let i = effective(&["*.log"], &["!keep.log"]);
        assert!(i.is_ignored_path("keep.log", false));
        let dir = effective(&["build/"], &["!build/keep.txt"]);
        assert!(dir.is_ignored_path("build/keep.txt", false));
        assert_eq!(dir.verdict("build", true), Verdict::Pruned);
    }

    #[test]
    fn a_global_bang_line_takes_back_only_global_skips() {
        let i = effective(&["*.log", "!keep.log"], &["*.log"]);
        assert!(
            i.is_ignored_path("keep.log", false),
            "the folder's own *.log still skips it"
        );
        let global_only = effective(&["*.log", "!keep.log"], &[]);
        assert!(!global_only.is_ignored_path("keep.log", false));
        assert!(global_only.is_ignored_path("app.log", false));
    }

    #[test]
    fn a_directory_either_layer_prunes_is_pruned() {
        let i = effective(&["build/"], &["*", "!*.txt"]);
        assert_eq!(i.verdict("build", true), Verdict::Pruned);
        let folder_prunes = effective(&["*", "!*.txt"], &["build/"]);
        assert_eq!(folder_prunes.verdict("build", true), Verdict::Pruned);
        assert_eq!(folder_prunes.verdict("src", true), Verdict::Descended);
        assert!(!folder_prunes.is_ignored_path("src/a.txt", false));
    }

    #[test]
    fn escaped_leading_bang_is_a_literal_name() {
        let i = ig(&["\\!important.txt"]);
        assert!(i.is_ignored_path("!important.txt", false));
        assert!(!i.is_ignored_path("important.txt", false));
        let hash = ig(&["\\#notes.md"]);
        assert!(hash.is_ignored_path("#notes.md", false));
    }

    #[test]
    fn escaped_trailing_space_is_kept() {
        let i = ig(&["foo\\ "]);
        assert!(i.is_ignored_path("foo ", false));
        assert!(!i.is_ignored_path("foo", false));
        assert_eq!(trim_pattern("  foo\\   "), "foo\\ ");
        assert_eq!(trim_pattern("  *.nds\t"), "*.nds");
    }

    #[test]
    fn bare_bang_matches_nothing() {
        let i = ig(&["*.log", "!"]);
        assert!(i.is_ignored_path("a.log", false));
        assert!(!ig(&["!"]).is_ignored_path("a.txt", false));
    }

    #[test]
    fn user_only_drops_the_system_layer() {
        let full = effective(&["secret.txt"], &["build/"]);
        let user = full.user_only();
        assert!(!user.is_ignored_path(".Trashes/x.txt", false));
        assert!(!user.is_ignored_path(".syncden.abc.tmp", false));
        assert!(user.is_ignored_path("secret.txt", false));
        assert!(user.is_ignored_path("build/out.o", false));
        let none = Ignorer::system_only().user_only();
        assert!(!none.is_ignored_path("anything/at/all.txt", false));
        assert!(!none.is_ignored_path(".Trashes/c.txt", false));
    }

    #[test]
    fn positive_only_lists_keep_todays_verdicts() {
        let i = ig(&["secret.txt", "node_modules", "build/", "/top.md", "a/**/b"]);
        assert!(i.is_ignored_path("secret.txt", false));
        assert!(i.is_ignored_path("a/b/secret.txt", false));
        assert!(i.is_ignored_path("a/node_modules/x.js", false));
        assert!(i.is_ignored_path("x/build/y/z.o", false));
        assert!(i.is_ignored_path("top.md", false));
        assert!(!i.is_ignored_path("x/top.md", false));
        assert!(i.is_ignored_path("a/x/b/c.txt", false));
        assert!(!i.is_ignored_path("a/keep.txt", false));
        for dir in ["a/node_modules", "x/build", "a/x/b"] {
            assert_eq!(i.verdict(dir, true), Verdict::Pruned, "{dir}");
        }
    }

    #[test]
    fn the_walk_and_is_ignored_path_agree() {
        let dirs = [
            "Pokemon",
            "Pokemon/old",
            "build",
            "build/sub",
            "keep",
            "keep/sub",
            "saves",
            "saves/deep",
        ];
        let files = [
            "top.sav",
            "top.nds",
            "Pokemon/a.sav",
            "Pokemon/a.nds",
            "Pokemon/old/b.sav",
            "build/x.sav",
            "build/sub/y.sav",
            "keep/a.txt",
            "keep/sub/b.txt",
            "saves/c.sav",
            "saves/deep/d.sav",
        ];
        for lines in [
            &["*", "!*.sav"][..],
            &["*", "!*/", "!*.sav"],
            &["!*.sav", "build/"],
            &["build/", "!*.sav"],
            &["*", "!keep/"],
            &["*", "!saves/*.sav"],
            &["Pokemon/", "!Pokemon/old/", "!Pokemon/old/**"],
        ] {
            assert_walk_agrees(&ig(lines), &dirs, &files);
        }
    }

    #[test]
    fn a_walk_that_starts_below_the_root_inherits_the_directories_above() {
        let i = ig(&["*", "!keep/"]);
        let state = i.state_of_dir("keep").expect("keep is walked");
        let (verdict, _) = i.judge(state, "keep/a.txt", false);
        assert_eq!(verdict, Verdict::Pruned, "* above still skips it");
        assert!(ig(&["build/"]).state_of_dir("build/sub").is_none());
    }

    #[test]
    fn only_mode_turns_the_include_list_around() {
        let rules = FolderRules {
            mode: FolderMode::Only,
            include: own(&["*.sav", "Games/saves/", "!old.sav"]),
            ignore: own(&["backups/"]),
        };
        assert_eq!(
            rules.allow_lines(),
            [
                "*",
                "!*.sav",
                "!**/*.sav/**",
                "!Games/saves/",
                "!Games/saves/**",
                "old.sav",
            ]
        );
        let i = Ignorer::effective(&[], &rules);
        assert!(!i.is_ignored_path("Games/saves/a.txt", false));
        assert!(
            i.is_ignored_path("backups/a.sav", false),
            "the skip list applies inside what the include list brings"
        );
    }

    #[test]
    fn a_global_bang_line_does_not_widen_a_sync_only_folder() {
        let i = sync_only(&["*.log", "!keep.log"], &["*.sav"], &[]);
        assert!(i.is_ignored_path("keep.log", false));
        assert!(!i.is_ignored_path("a.sav", false));
    }

    #[test]
    fn an_include_cannot_bring_back_what_the_global_list_skips() {
        let i = sync_only(&["*.log"], &["*.log", "saves/"], &[]);
        assert!(i.is_ignored_path("app.log", false));
        assert!(i.is_ignored_path("saves/app.log", false));
        assert!(!i.is_ignored_path("saves/a.sav", false));
    }

    #[test]
    fn an_include_bang_line_keeps_a_leading_bang_or_hash_literal() {
        let rules = FolderRules {
            mode: FolderMode::Only,
            include: own(&["*", "!!draft.txt", "!#notes.md", "! spaced"]),
            ignore: Vec::new(),
        };
        assert_eq!(
            rules.allow_lines(),
            [
                "*",
                "!*",
                "!**/*/**",
                "\\!draft.txt",
                "\\#notes.md",
                "\\ spaced"
            ]
        );
        let i = Ignorer::effective(&[], &rules);
        assert!(i.is_ignored_path("!draft.txt", false));
        assert!(i.is_ignored_path("#notes.md", false));
        assert!(i.is_ignored_path(" spaced", false));
        assert!(!i.is_ignored_path("draft.txt", false));
    }

    #[test]
    fn except_mode_adds_no_allow_lines() {
        let rules = FolderRules {
            mode: FolderMode::Except,
            include: own(&["*.sav"]),
            ignore: own(&["*.nds"]),
        };
        assert!(
            rules.allow_lines().is_empty(),
            "an include list waits for only mode"
        );
        let i = Ignorer::effective(&own(&["*.tmp"]), &rules);
        assert!(i.is_ignored_path("a.nds", false));
        assert!(i.is_ignored_path("a.tmp", false));
        assert!(!i.is_ignored_path("a.txt", false));
    }

    #[test]
    fn only_mode_syncs_only_matching_files_at_any_depth() {
        let i = sync_only(&[], &["*.sav"], &[]);
        for kept in ["top.sav", "Pokemon/a.sav", "Pokemon/old/b.sav"] {
            assert!(!i.is_ignored_path(kept, false), "{kept}");
        }
        for skipped in ["top.nds", "Pokemon/a.nds", "notes.txt"] {
            assert!(i.is_ignored_path(skipped, false), "{skipped}");
        }
        assert_eq!(i.verdict("Pokemon", true), Verdict::Descended);
    }

    #[test]
    fn a_directory_include_brings_its_contents() {
        for include in ["saves", "saves/"] {
            let i = sync_only(&[], &[include], &[]);
            for kept in ["saves/a.sav", "saves/deep/b.txt", "Games/saves/c.sav"] {
                assert!(!i.is_ignored_path(kept, false), "{include}: {kept}");
            }
            assert!(!i.is_ignored_path("Games/saves", true), "{include}");
            assert!(i.is_ignored_path("Games/notes.txt", false), "{include}");
        }
        let anchored = sync_only(&[], &["Games/saves"], &[]);
        assert!(!anchored.is_ignored_path("Games/saves/deep/a.sav", false));
        assert!(
            anchored.is_ignored_path("Other/saves/a.sav", false),
            "anchored to the root"
        );
        assert!(anchored.is_ignored_path("Games/notes.txt", false));
    }

    #[test]
    fn global_junk_stays_ignored_inside_an_included_directory() {
        let i = sync_only(&[".DS_Store", "*.tmp"], &["saves/"], &[]);
        assert!(i.is_ignored_path("saves/.DS_Store", false));
        assert!(i.is_ignored_path("saves/deep/x.tmp", false));
        assert!(!i.is_ignored_path("saves/deep/a.sav", false));
    }

    #[test]
    fn a_skip_line_overrides_an_include() {
        let i = sync_only(&[], &["*.sav"], &["backups/"]);
        assert!(i.is_ignored_path("backups/a.sav", false));
        assert!(i.is_ignored_path("Games/backups/a.sav", false));
        assert!(!i.is_ignored_path("Games/a.sav", false));
    }

    #[test]
    fn an_include_line_written_with_a_bang_takes_back_an_earlier_include() {
        let i = sync_only(&[], &["*.doc", "!test.doc"], &[]);
        assert!(!i.is_ignored_path("report.doc", false));
        assert!(i.is_ignored_path("test.doc", false));
        assert!(i.is_ignored_path("drafts/test.doc", false));
        let later = sync_only(&[], &["!test.doc", "*.doc"], &[]);
        assert!(
            !later.is_ignored_path("test.doc", false),
            "the later line decides"
        );
    }

    #[test]
    fn an_include_that_reaches_inside_already_gets_no_contents_line() {
        let rules = FolderRules {
            mode: FolderMode::Only,
            include: own(&["saves/**", "**"]),
            ignore: Vec::new(),
        };
        assert_eq!(rules.allow_lines(), ["*", "!saves/**", "!**"]);
    }

    #[test]
    fn a_directory_only_include_ending_in_stars_brings_only_what_its_directories_hold() {
        let rules = FolderRules {
            mode: FolderMode::Only,
            include: own(&["saves/**/", "**/"]),
            ignore: Vec::new(),
        };
        assert_eq!(
            rules.allow_lines(),
            ["*", "!saves/**/", "!saves/*/**", "!**/", "!*/**"]
        );
        let i = sync_only(&[], &["saves/**/"], &[]);
        assert!(!i.is_ignored_path("saves/deep/a.sav", false));
        assert!(!i.is_ignored_path("saves/deep/er/b.sav", false));
        assert!(
            i.is_ignored_path("saves/a.sav", false),
            "the skip line saves/**/ leaves this file alone too"
        );
        assert!(i.is_ignored_path("other/a.sav", false));
        let any = sync_only(&[], &["**/"], &[]);
        assert!(!any.is_ignored_path("a/b.txt", false));
        assert!(any.is_ignored_path("top.txt", false));
    }

    #[test]
    fn a_skip_bang_line_does_not_widen_a_sync_only_folder() {
        let i = sync_only(&[], &["*.doc"], &["*.tmp", "!keep.tmp", "!notes.txt"]);
        assert!(i.is_ignored_path("keep.tmp", false));
        assert!(i.is_ignored_path("notes.txt", false));
        assert!(!i.is_ignored_path("report.doc", false));
        let taken_back = sync_only(&[], &["*.doc"], &["drafts/", "!drafts/final.doc"]);
        assert!(!taken_back.is_ignored_path("drafts/final.doc", false));
        assert!(taken_back.is_ignored_path("drafts/early.doc", false));
        assert_eq!(taken_back.verdict("drafts", true), Verdict::Descended);
    }

    #[test]
    fn only_a_line_that_is_not_a_bang_line_includes_something() {
        let mut rules = FolderRules {
            mode: FolderMode::Only,
            include: own(&["!old.sav"]),
            ignore: Vec::new(),
        };
        assert!(!rules.includes_something());
        rules.include.push("*.sav".to_owned());
        assert!(rules.includes_something());
        assert!(!NO_RULES.includes_something());
    }

    #[test]
    fn walk_and_is_ignored_path_agree_in_only_mode() {
        let dirs = ["Pokemon", "Pokemon/old", "saves", "saves/deep", "backups"];
        let files = [
            "top.sav",
            "top.nds",
            "Pokemon/a.sav",
            "Pokemon/old/b.sav",
            "saves/c.txt",
            "saves/deep/d.tmp",
            "backups/e.sav",
        ];
        for ignorer in [
            sync_only(&["*.tmp"], &["*.sav", "saves"], &["backups/"]),
            sync_only(&[], &["Pokemon/old/", "!b.sav"], &[]),
            sync_only(&["saves/deep/", "*.nds", "!top.nds"], &["*"], &[]),
            sync_only(&[], &["*.sav", "saves/**/"], &["Pokemon/", "!Pokemon/old/"]),
            effective(
                &["*", "!*.sav", "!saves/**"],
                &["Pokemon/", "!Pokemon/old/**"],
            ),
        ] {
            assert_walk_agrees(&ignorer, &dirs, &files);
        }
    }
}
