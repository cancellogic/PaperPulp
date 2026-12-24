//! Built-in tactile analogue instruments.

pub mod book;
pub mod button;
pub mod chart;
pub mod controls;
pub mod gauge;
pub mod in_tray;
pub mod plotter;
pub mod dial;
pub mod keyboard;
pub mod stage;
pub mod timeline;
pub mod lanes;
pub mod loom;
pub mod loupe;
pub mod meters;
pub mod notebook;
pub mod polygon;
pub mod popup;
pub mod shirt;
pub mod slider;
pub mod sparkline;
pub mod switches;
pub mod teleprinter;
pub mod text_input;
pub mod what;
pub mod wheel;

pub use book::{Book, Shelf};
pub use button::{Button, CycleButton, Label};
pub use notebook::Notebook;
pub use dial::Dial;
pub use in_tray::InTray;
pub use keyboard::{Keyboard, KeyboardHandle, KeyboardMsg, Layout as KeyboardLayout};
pub use stage::{Look, Prop, PropCtx, Stage, DEPTH_STOPS};
pub use lanes::LightnessLanes;
pub use loom::PlaidLoom;
pub use loupe::{tether, Loupe};
pub use polygon::PolygonGlyph;
pub use popup::{Popup, PopupHandle};
pub use shirt::TShirtPalette;
pub use slider::{Orientation, Slider};
pub use teleprinter::{PrinterHandle, Teleprinter};
pub use text_input::{InputMode, TextInput};
pub use wheel::ColorWheel;
pub use controls::{LedColor, LedLight, RockerSwitch, ScrubNumber, ToggleSwitch};
pub use gauge::{DialGauge, GaugeState, GaugeWatch, Livery, TrendPer, WatchFace};
pub use chart::{ChartVar, InkLife, RotaryChart};
pub use plotter::{Oscilloscope, PlotVar, ScopeVar, XyPlotter};

pub use meters::{BarMeter, CabinProgress, DigitalReadout, DisplayStyle, ProgressForm};
pub use sparkline::{SparkVar, Sparkline};
pub use switches::{GuardSwitch, LockoutSwitch, WaferSwitch};

pub use what::WhatButton;
