#![cfg(test)]
use super::*;
use super::state::RefreshPolicy;
use super::state::PagePreferences;


#[cfg(test)]
mod tests {
    // Import only the items under test: a glob of the parent also brings in
    // GPUI's `test` attribute macro and makes `#[test]` recurse.
    use super::{PagePreferences, RefreshPolicy};

    #[test]
    fn page_preferences_default_to_full_prewarm_and_after_exit() {
        let preferences: PagePreferences = serde_json::from_str("{}").unwrap();
        assert!(preferences.icon_prewarm);
        assert_eq!(preferences.refresh_policy, RefreshPolicy::AfterExit);
        assert_eq!(preferences.refresh_minutes, 30);
    }

    #[test]
    fn refresh_policy_round_trips_through_json() {
        for (policy, text) in [
            (RefreshPolicy::Off, "\"off\""),
            (RefreshPolicy::AfterExit, "\"after_exit\""),
            (RefreshPolicy::Interval, "\"interval\""),
        ] {
            assert_eq!(serde_json::to_string(&policy).unwrap(), text);
            assert_eq!(serde_json::from_str::<RefreshPolicy>(text).unwrap(), policy);
        }
    }
}
