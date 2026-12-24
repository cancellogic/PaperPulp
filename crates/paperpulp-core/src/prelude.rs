//! Everyday PaperPulp imports in a single `use paperpulp_core::prelude::*;`.

pub use crate::bubble::{Answer, Bubble, BubbleKind, DialogueEntry, DialogueLog, Voice};
pub use crate::desk::{
    Accordion, Desk, Edge, LayoutStyle, PieceHandle, PieceId, Placement, Pocket, PocketId,
    Speaker, Spot,
};
pub use crate::geom::{Rect, Vec2};
pub use crate::glyph;
pub use crate::pages::{Binding, ReadingDirection};
pub use crate::piece::{BoundPiece, Event, Fold, Key, KeyPos, Piece, Theme, Touch};
pub use crate::plaid::{Plaid, Sett};
pub use crate::radial::{RadialAction, RadialNode, RadialTrigger, RadialVar};
pub use crate::text::{Align, FontRole};
pub use crate::text_size::{TEXT_HUGE, TEXT_LARGE, TEXT_NORMAL, TEXT_SMALL, TEXT_TINY};
pub use crate::var::{ListVar, PulseVar, TextVar, Var};
pub use crate::widgets::{
    BarMeter, Book, Button, CabinProgress, ProgressForm, ChartVar, ColorWheel, CycleButton, Dial, DialGauge,
    DigitalReadout, DisplayStyle, GaugeState, GaugeWatch, GuardSwitch, InTray, InkLife, InputMode,
    Keyboard, KeyboardHandle, KeyboardLayout, KeyboardMsg, Stage, Prop, PropCtx, Look, Label, LedColor, LedLight, LightnessLanes, Livery, LockoutSwitch, Loupe,
    Notebook, Orientation, Oscilloscope, PlaidLoom, PlotVar, PolygonGlyph, Popup, PopupHandle,
    PrinterHandle, RockerSwitch, RotaryChart, ScopeVar, ScrubNumber, Shelf, Slider, SparkVar,
    Sparkline, TShirtPalette, Teleprinter, TextInput, ToggleSwitch, TrendPer, WaferSwitch,
    WatchFace, WhatButton, XyPlotter,
};
