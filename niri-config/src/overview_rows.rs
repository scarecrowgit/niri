//! ashd: the overview that shows the strips of all workspaces in rows on one screen.
//!
//! Off unless its block is present:
//!
//! ```kdl
//! overview {
//!     rows {
//!         max-zoom 0.46
//!         margins left=32 right=32 top=112 bottom=66
//!         gap 48
//!         row-gap 24
//!
//!         font "Geist"
//!         number-font "Geist Mono"
//!         color "#A1A1A1"
//!         active-color "#FFFFFF"
//!         number-color "#808080"
//!         outline-color "#2E2E2E"
//!         empty-color "#222222"
//!         empty-text "Drop a window here"
//!         icon-cap "round"
//!         icon-join "round"
//!
//!         icon "M5 4h14a2 2 0 0 1 2 2v12a2 2 0 0 1 -2 2h-14z" app-id="^kitty$"
//!     }
//! }
//! ```

use crate::appearance::Color;
use crate::icon_stroke::{IconCap, IconJoin, IconStroke};
use crate::utils::{MergeWith, RegexEq};
use crate::FloatOrInt;

/// Final config of the overview in rows.
#[derive(Debug, Clone, PartialEq)]
pub struct OverviewRows {
    pub off: bool,
    /// The windows are not drawn larger than this, however few there are.
    pub max_zoom: f64,
    /// The room in the working area that the shell needs around the rows.
    pub margins: RowsMargins,
    /// Between the strips of a row.
    pub gap: f64,
    /// Between the captions of a row and the next one.
    pub row_gap: f64,
    /// Pango font descriptions; their sizes are ignored.
    pub font: String,
    pub number_font: String,
    /// Captions.
    pub color: Color,
    /// The caption of the aimed window, and an empty workspace under the pointer.
    pub active_color: Color,
    /// Numbers and the text in an empty workspace.
    pub number_color: Color,
    /// The line around a window.
    pub outline_color: Color,
    /// The line around an empty workspace.
    pub empty_color: Color,
    pub empty_text: String,
    /// Of the icons that have none of their own.
    pub icon_cap: IconCap,
    pub icon_join: IconJoin,
    /// The first one that matches the app id of a window is the icon of its caption.
    pub icons: Vec<AppIcon>,
}

/// Distances from the edges of the working area.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct RowsMargins {
    pub left: f64,
    pub right: f64,
    pub top: f64,
    pub bottom: f64,
}

/// The icon of an app: the `d` of an SVG path in a box of 24x24, drawn as a line.
#[derive(knuffel::Decode, Debug, Clone, PartialEq, Eq)]
pub struct AppIcon {
    #[knuffel(argument)]
    pub path: String,
    #[knuffel(property, str)]
    pub app_id: RegexEq,
    #[knuffel(property)]
    pub cap: Option<IconCap>,
    #[knuffel(property)]
    pub join: Option<IconJoin>,
}

impl OverviewRows {
    /// The icon for windows of this app, and how it is drawn, or the plain one.
    pub fn icon(&self, app_id: &str) -> (Option<&AppIcon>, IconStroke) {
        let mut icons = self.icons.iter();
        let icon = icons.find(|icon| icon.app_id.0.is_match(app_id));
        let stroke = IconStroke {
            cap: self.icon_cap,
            join: self.icon_join,
        };
        let own = icon.map_or((None, None), |icon| (icon.cap, icon.join));
        (icon, stroke.or_own(own.0, own.1))
    }
}

impl Default for OverviewRows {
    fn default() -> Self {
        let gray = |x| Color::from_rgba8_unpremul(x, x, x, 0xff);
        Self {
            off: true,
            max_zoom: 0.46,
            margins: RowsMargins {
                left: 32.,
                right: 32.,
                top: 112.,
                bottom: 66.,
            },
            gap: 48.,
            row_gap: 24.,
            font: String::from("sans"),
            number_font: String::from("monospace"),
            color: gray(0xa1),
            active_color: gray(0xff),
            number_color: gray(0x80),
            outline_color: gray(0x2e),
            empty_color: gray(0x22),
            empty_text: String::from("Drop a window here"),
            icon_cap: IconCap::Round,
            icon_join: IconJoin::Round,
            icons: Vec::new(),
        }
    }
}

/// One `rows {}` section as parsed from the config.
#[derive(knuffel::Decode, Debug, Default, Clone, PartialEq)]
pub struct OverviewRowsPart {
    #[knuffel(child)]
    pub off: bool,
    #[knuffel(child)]
    pub on: bool,
    #[knuffel(child, unwrap(argument))]
    pub max_zoom: Option<FloatOrInt<0, 1>>,
    #[knuffel(child)]
    pub margins: Option<RowsMarginsPart>,
    #[knuffel(child, unwrap(argument))]
    pub gap: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child, unwrap(argument))]
    pub row_gap: Option<FloatOrInt<0, 1024>>,
    #[knuffel(child, unwrap(argument))]
    pub font: Option<String>,
    #[knuffel(child, unwrap(argument))]
    pub number_font: Option<String>,
    #[knuffel(child)]
    pub color: Option<Color>,
    #[knuffel(child)]
    pub active_color: Option<Color>,
    #[knuffel(child)]
    pub number_color: Option<Color>,
    #[knuffel(child)]
    pub outline_color: Option<Color>,
    #[knuffel(child)]
    pub empty_color: Option<Color>,
    #[knuffel(child, unwrap(argument))]
    pub empty_text: Option<String>,
    #[knuffel(child, unwrap(argument))]
    pub icon_cap: Option<IconCap>,
    #[knuffel(child, unwrap(argument))]
    pub icon_join: Option<IconJoin>,
    #[knuffel(children(name = "icon"))]
    pub icons: Vec<AppIcon>,
}

#[derive(knuffel::Decode, Debug, Default, Clone, Copy, PartialEq)]
pub struct RowsMarginsPart {
    #[knuffel(property)]
    pub left: Option<FloatOrInt<0, 65535>>,
    #[knuffel(property)]
    pub right: Option<FloatOrInt<0, 65535>>,
    #[knuffel(property)]
    pub top: Option<FloatOrInt<0, 65535>>,
    #[knuffel(property)]
    pub bottom: Option<FloatOrInt<0, 65535>>,
}

impl MergeWith<RowsMarginsPart> for RowsMargins {
    fn merge_with(&mut self, part: &RowsMarginsPart) {
        merge!((self, part), left, right, top, bottom);
    }
}

impl MergeWith<OverviewRowsPart> for OverviewRows {
    fn merge_with(&mut self, part: &OverviewRowsPart) {
        // The presence of a block turns it on, unless it says `off`.
        self.off = part.off && !part.on;

        merge!((self, part), max_zoom, margins, gap, row_gap);
        merge_clone!((self, part), font, number_font, empty_text);
        merge_clone!((self, part), color, active_color, number_color);
        merge_clone!((self, part), outline_color, empty_color);
        merge_clone!((self, part), icon_cap, icon_join);

        // Those of a later block come first, so that they can replace earlier ones.
        self.icons.splice(0..0, part.icons.iter().cloned());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Config;

    fn parse(text: &str) -> OverviewRows {
        Config::parse_mem(text).unwrap().overview.rows
    }

    #[test]
    fn rows_are_off_without_their_block() {
        for text in ["", "overview { zoom 0.4; }", "overview { rows { off; }; }"] {
            assert_eq!(parse(text), OverviewRows::default(), "{text}");
        }
        let on = OverviewRows {
            off: false,
            ..Default::default()
        };
        assert_eq!(parse("overview { rows; }"), on);
    }

    #[test]
    fn rows_parse_and_merge() {
        let rows = parse(
            r##"
            overview {
                rows {
                    max-zoom 0.4
                    margins left=8 top=100
                    gap 40
                    font "Geist"
                    active-color "#ff0000"
                    empty-text ""
                    icon-cap "square"
                    icon-join "miter"
                    icon "M3 12h6" app-id="^zen$" cap="round" join="round"
                    icon "M5 4h14" app-id="kitty|foot"
                }
            }
            "##,
        );
        // As with an include after it.
        let mut rows = rows;
        rows.merge_with(&OverviewRowsPart {
            row_gap: Some(FloatOrInt(10.)),
            icon_cap: Some(IconCap::Butt),
            icons: vec![AppIcon {
                path: String::from("M1 1"),
                app_id: "^foot$".parse().unwrap(),
                cap: None,
                join: None,
            }],
            ..Default::default()
        });
        assert!(!rows.off);
        assert_eq!((rows.max_zoom, rows.gap, rows.row_gap), (0.4, 40., 10.));
        let margins = RowsMargins {
            left: 8.,
            right: 32.,
            top: 100.,
            bottom: 66.,
        };
        assert_eq!(rows.margins, margins);
        assert_eq!(
            (rows.font.as_str(), rows.empty_text.as_str()),
            ("Geist", "")
        );
        let red = Color::from_rgba8_unpremul(0xff, 0, 0, 0xff);
        assert_eq!(rows.active_color, red);

        let icon = |app: &str| rows.icon(app).0.map(|icon| icon.path.as_str());
        assert_eq!(icon("kitty"), Some("M5 4h14"));
        assert_eq!(icon("foot"), Some("M1 1"));
        assert_eq!(icon("zen-twilight"), None);
        let sharp = IconStroke {
            cap: IconCap::Butt,
            join: IconJoin::Miter,
        };
        // The plain one as well.
        for app in ["kitty", "foot", "zen-twilight"] {
            assert_eq!(rows.icon(app).1, sharp, "{app}");
        }
        assert_eq!(rows.icon("zen").1, IconStroke::default());
    }
}
