//! All user-facing text. Swedish only in v1; add languages by turning these
//! constants into a lookup keyed on locale, without touching call sites.

pub const APP_NAME: &str = "Glimt";
pub const EMPTY_TITLE: &str = "Ingen fil öppen";
pub const EMPTY_HINT: &str = "Släpp en PDF här, eller öppna en med Arkiv-menyn (kommer i M1).";
pub const RECEIVED_FILES: &str = "Mottagna filer";
pub const RENDERER: &str = "Rendering";
pub const SOFTWARE_RENDERER_NOTE: &str = "Programvarurendering (ingen GPU hittades)";
