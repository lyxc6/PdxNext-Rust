    use super::editor::client_has_usable_key;
    use super::prelude::{mcp, Capability, KeyGrant, KeyInfo};
    use super::state::{Expiry, McpPageState};

    fn key(label: &str, enabled: bool, expires_at: Option<u64>) -> KeyInfo {
        KeyInfo {
            id: format!("id-{label}"),
            grant: KeyGrant {
                label: label.to_string(),
                capabilities: vec![Capability::BrowseGames],
                enabled,
                expires_at,
            },
        }
    }

    #[test]
    fn editing_permissions_keeps_the_original_expiry_instant() {
        let mut state = McpPageState::default();
        let far = mcp::now_unix() + 45 * 86_400;
        state.editing = Some("key-1".to_string());
        state.draft_expires_at = Some(far);
        assert_eq!(state.draft_expiry(), Expiry::Days90);

        // Re-picking the bucket already displayed must not round 45 days to 90.
        state.set_draft_expiry(Expiry::Days90);
        assert_eq!(state.draft_expires_at, Some(far));

        // Picking a different bucket recomputes the instant from now.
        let before = mcp::now_unix();
        state.set_draft_expiry(Expiry::Days7);
        let after = mcp::now_unix();
        let value = state.draft_expires_at.expect("expiry set");
        assert!(value >= before + 7 * 86_400 && value <= after + 7 * 86_400);
        assert_eq!(state.draft_expiry(), Expiry::Days7);

        state.set_draft_expiry(Expiry::Never);
        assert_eq!(state.draft_expires_at, None);
        assert_eq!(state.draft_expiry(), Expiry::Never);
    }

    #[test]
    fn keyed_template_requires_an_enabled_unexpired_key_for_the_client() {
        let usable = vec![key("Codex", true, None)];
        assert!(client_has_usable_key(&usable, "Codex"));
        assert!(!client_has_usable_key(&usable, "Cursor"));

        let disabled = vec![key("Codex", false, None)];
        assert!(!client_has_usable_key(&disabled, "Codex"));

        let expired = vec![key("Codex", true, Some(1))];
        assert!(!client_has_usable_key(&expired, "Codex"));

        // A second key for the same client still makes the client usable.
        let mixed = vec![key("Codex", false, None), key("Codex 2", true, None)];
        assert!(client_has_usable_key(&mixed, "Codex"));
    }
