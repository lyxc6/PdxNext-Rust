mod tests {
    use super::super::actions_edit::{normalize_visibility_choice, split_tags, visibility_label};
    use crate::ui::shared::Lang;


    #[test]
    fn tags_split_and_deduplicate() {
        assert_eq!(
            split_tags("autonomy, UI，地图; autonomy ; 中文"),
            vec!["autonomy", "UI", "地图", "中文"]
        );
    }

    #[test]
    fn visibility_helpers_are_stable() {
        assert_eq!(normalize_visibility_choice("FRIENDS"), "friends");
        assert_eq!(normalize_visibility_choice("unknown"), "public");
        assert_eq!(visibility_label("2", Lang::Zh), "私密");
    }
}
