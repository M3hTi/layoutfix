//! layoutfix core: fixes Persian ⇄ English text typed with the wrong keyboard layout.
//! Pure Rust, no OS dependencies.

pub mod detect;
pub mod lang;
pub mod layout;

pub use detect::{Decision, Engine, Fix, Kind, Mode, Notice, Options, TokenReport};
pub use lang::{english, persian, Dictionary, FreqDict, LangModel, Score, Source};
pub use layout::{bundled_pair, Layout, LayoutPair, PersianVariant, Side};

/// Engine for the bundled en-US ↔ Persian pair (side A = English, side B = Persian).
pub fn engine(variant: PersianVariant, options: Options) -> Engine {
    Engine::new(bundled_pair(variant), [english(), persian()], options)
}
