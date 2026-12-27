//! The colours a person can give a project, a service or a server.

/// Hues in `resources/css/app.css` (`--hue-*`). Red, amber and orange are left out: a name in
/// them reads as an alarm.
pub const COLORS: [&str; 7] = ["slate", "lime", "green", "teal", "blue", "violet", "pink"];

#[cfg(test)]
mod tests {
    use super::*;

    /// The browser's list and the style sheet name the same colours.
    #[test]
    fn the_page_offers_the_same_colours() {
        let quoted = COLORS.map(|color| format!("'{color}'")).join(", ");
        assert!(include_str!("../../resources/js/types/look.ts").contains(&format!("[{quoted}]")));

        let css = include_str!("../../resources/css/app.css");
        for color in COLORS {
            assert!(css.contains(&format!("--hue-{color}:")), "{color}");
        }
        assert_eq!(css.matches("    --hue-").count(), COLORS.len());
    }
}
