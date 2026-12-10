//! Billing (`/api/billing/me`): the account's plan, usage and quota. The
//! daemon proxies the relay's `/billing/me` through this type, which keeps the
//! fields the apps read and drops the rest.

use serde::{Deserialize, Serialize};
use typeshare_annotation::typeshare;

use crate::Int64;
use crate::serde_util::none_or_empty;

/// `GET /api/billing/me` body: this account's plan, usage and quota.
#[typeshare]
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BillingMeResponse {
    pub plan_id: String,
    pub plan_name: String,
    /// Stripe's subscription status (`trialing`, `active`, ...); absent without
    /// an active subscription.
    #[serde(default, skip_serializing_if = "none_or_empty")]
    pub subscription_status: Option<String>,
    /// Unix epoch seconds; absent without an active subscription.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub current_period_end: Option<Int64>,
    pub storage_bytes_used: Int64,
    pub storage_bytes_quota: Int64,
    pub devices_used: Int64,
    pub devices_quota: Int64,
    /// The largest file this account may upload, in plaintext bytes, as the
    /// relay enforces it; `0` is no limit.
    pub max_file_size: Int64,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn me_keeps_what_the_apps_read_from_the_relay() {
        let me: BillingMeResponse = serde_json::from_str(
            r#"{"plan_id":"free","plan_name":"Free","subscription_status":"","has_used_trial":false,
                "has_stripe_customer":false,"storage_bytes_used":0,"storage_bytes_quota":1,
                "devices_used":0,"devices_quota":1,"max_file_size":104857600}"#,
        )
        .unwrap();
        assert_eq!(me.max_file_size, 104_857_600);
        let json = serde_json::to_string(&me).unwrap();
        assert!(!json.contains("subscription_status"), "{json}");
        assert!(!json.contains("current_period_end"), "{json}");
        assert!(!json.contains("has_used_trial"), "{json}");
    }
}
