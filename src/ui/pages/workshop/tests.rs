use super::service::{direct_workshop_item, requires_steam_host, should_load_comments};
use super::state::{AccountOperation, DetailTab, Scope};
use crate::ui::shared::Lang;

    #[test]
    fn comments_are_requested_once_the_tab_is_open_and_nothing_is_loaded() {
        assert!(should_load_comments(DetailTab::Comments, false, false));
        assert!(!should_load_comments(DetailTab::Comments, true, false));
        assert!(!should_load_comments(DetailTab::Comments, false, true));
        assert!(!should_load_comments(DetailTab::Description, false, false));
    }

    #[test]
    fn account_operations_follow_the_requested_intent() {
        assert_eq!(AccountOperation::from_intent(None), AccountOperation::Status);
        assert_eq!(
            AccountOperation::from_intent(Some(true)),
            AccountOperation::Subscribe
        );
        assert_eq!(
            AccountOperation::from_intent(Some(false)),
            AccountOperation::Unsubscribe
        );
        assert_eq!(AccountOperation::Subscribe.label(Lang::Zh), "正在订阅…");
        assert_eq!(
            AccountOperation::Unsubscribe.label(Lang::En),
            "Unsubscribing…"
        );
    }

    #[test]
    fn status_and_retry_never_start_the_steam_host() {
        assert!(!requires_steam_host(None));
        assert!(requires_steam_host(Some(true)));
        assert!(requires_steam_host(Some(false)));
    }

    #[test]
    fn direct_items_keep_the_full_workshop_id() {
        let id = u64::from(u32::MAX) + 77;
        let item = direct_workshop_item(255_710, id);
        assert_eq!(item.app_id, 255_710);
        assert_eq!(item.id, id.to_string());
        assert_eq!(item.source, "steam");
    }

    #[test]
    fn only_the_installed_scope_uses_local_items() {
        assert!(!Scope::Mods.local());
        assert!(!Scope::Collections.local());
        assert!(Scope::Installed.local());
    }
