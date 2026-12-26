//! ashd: how the lines of an app's icon end and meet, in the band of the switcher and in the
//! captions of the overview in rows.
//!
//! Both blocks have it for all of their icons, and an icon may have its own:
//!
//! ```kdl
//! icon-cap "square"
//! icon-join "miter"
//! icon "M3 4h18v16h-18z" app-id="^kitty$"
//! icon "M9 13.5l8-7-5.5 10" app-id="^telegram$" cap="round" join="round"
//! ```

/// The end of a line, as `stroke-linecap` of an SVG.
#[derive(knuffel::DecodeScalar, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum IconCap {
    #[default]
    Round,
    /// Flat, right where the line ends.
    Butt,
    /// Flat, half of the width of the line further.
    Square,
}

/// A corner of a line, as `stroke-linejoin` of an SVG.
#[derive(knuffel::DecodeScalar, Debug, Default, Clone, Copy, PartialEq, Eq)]
pub enum IconJoin {
    #[default]
    Round,
    /// Sharp.
    Miter,
}

/// What an icon is drawn with.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct IconStroke {
    pub cap: IconCap,
    pub join: IconJoin,
}

impl IconStroke {
    /// With what an icon has of its own.
    pub fn or_own(self, cap: Option<IconCap>, join: Option<IconJoin>) -> Self {
        Self {
            cap: cap.unwrap_or(self.cap),
            join: join.unwrap_or(self.join),
        }
    }
}
