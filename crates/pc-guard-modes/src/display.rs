use pc_guard_core::modes::DisplayModeConfig;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplaySample {
    pub device: String,
    pub width: u32,
    pub height: u32,
    pub refresh_hz: u32,
}

impl DisplaySample {
    pub fn is_blank(&self) -> bool {
        self.width == 0 || self.height == 0 || self.refresh_hz == 0
    }
}

pub fn is_parsec_resolution(sample: &DisplaySample, parsec: &DisplayModeConfig) -> bool {
    sample.width == parsec.width && sample.height == parsec.height
}

pub fn refresh_compatible(requested: u32, actual: u32) -> bool {
    requested == actual
        || (requested == 60 && actual == 59)
        || (requested == 59 && actual == 60)
}

pub fn restore_mode(
    saved: Option<&DisplaySample>,
    parsec: &DisplayModeConfig,
    fallback: &DisplayModeConfig,
    device: &str,
) -> DisplaySample {
    if let Some(saved) = saved {
        if !saved.is_blank() && !is_parsec_resolution(saved, parsec) {
            return saved.clone();
        }
    }
    DisplaySample {
        device: device.to_string(),
        width: fallback.width,
        height: fallback.height,
        refresh_hz: fallback.refresh_hz,
    }
}
