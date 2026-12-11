use base64::Engine;
use serde::Deserialize;
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Deserialize)]
pub struct DigitizerSpec {
    #[serde(rename = "Width")]
    pub width: f32,
    #[serde(rename = "Height")]
    pub height: f32,
    #[serde(rename = "MaxX")]
    pub max_x: f32,
    #[serde(rename = "MaxY")]
    pub max_y: f32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct PenSpec {
    #[serde(rename = "MaxPressure")]
    pub max_pressure: u32,
    #[serde(rename = "ButtonCount", default)]
    #[allow(dead_code)]
    pub button_count: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct TabletSpecifications {
    #[serde(rename = "Digitizer")]
    pub digitizer: Option<DigitizerSpec>,
    #[serde(rename = "Pen")]
    pub pen: Option<PenSpec>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawDeviceIdentifier {
    #[serde(rename = "VendorID")]
    pub vendor_id: i32,
    #[serde(rename = "ProductID")]
    pub product_id: i32,
    #[serde(rename = "InputReportLength")]
    pub input_report_length: Option<u32>,
    #[serde(rename = "OutputReportLength")]
    pub output_report_length: Option<u32>,
    #[serde(rename = "ReportParser", default)]
    pub report_parser: String,
    #[serde(rename = "FeatureInitReport", default)]
    pub feature_init_report: Option<Vec<String>>,
    #[serde(rename = "OutputInitReport", default)]
    pub output_init_report: Option<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RawTabletConfig {
    #[serde(rename = "Name")]
    pub name: String,
    #[serde(rename = "Specifications")]
    pub specifications: TabletSpecifications,
    #[serde(rename = "DigitizerIdentifiers", default)]
    pub digitizer_identifiers: Vec<RawDeviceIdentifier>,
}

#[derive(Debug, Clone)]
pub struct DeviceMatchSpec {
    pub vendor_id: u16,
    pub product_id: u16,
    pub input_report_length: Option<u32>,
    #[allow(dead_code)]
    pub output_report_length: Option<u32>,
    pub report_parser: String,
    pub feature_init_reports: Vec<Vec<u8>>,
    pub output_init_reports: Vec<Vec<u8>>,
}

#[derive(Debug, Clone)]
pub struct TabletProfile {
    pub name: String,
    pub width_mm: f32,
    pub height_mm: f32,
    pub max_x: f32,
    pub max_y: f32,
    pub max_pressure: u32,
    pub identifiers: Vec<DeviceMatchSpec>,
}

#[derive(Debug, Clone)]
pub struct TabletDatabase {
    pub tablets: Vec<TabletProfile>,
}

impl TabletDatabase {
    pub fn load_default() -> Self {
        let mut dirs = Vec::new();
        if let Ok(exe) = std::env::current_exe() {
            if let Some(p) = exe.parent() {
                dirs.push(p.join("configs"));
                if let Some(pp) = p.parent() {
                    dirs.push(pp.join("configs"));
                    if let Some(ppp) = pp.parent() {
                        dirs.push(ppp.join("configs"));
                    }
                }
            }
        }
        dirs.push(PathBuf::from("configs"));

        for d in dirs {
            if d.is_dir() {
                return Self::load_from_dir(&d);
            }
        }
        Self { tablets: Vec::new() }
    }

    pub fn load_from_dir(root: &Path) -> Self {
        let mut tablets = Vec::new();
        let mut stack = vec![root.to_path_buf()];
        let b64 = base64::engine::general_purpose::STANDARD;

        while let Some(dir) = stack.pop() {
            let Ok(entries) = fs::read_dir(&dir) else {
                continue;
            };
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    stack.push(path);
                } else if path.extension().and_then(|e| e.to_str()) == Some("json") {
                    if let Ok(content) = fs::read_to_string(&path) {
                        if let Ok(raw) = serde_json::from_str::<RawTabletConfig>(&content) {
                            let Some(dig) = raw.specifications.digitizer else {
                                continue;
                            };
                            if dig.width <= 0.0 || dig.height <= 0.0 || dig.max_x <= 0.0 || dig.max_y <= 0.0 {
                                continue;
                            }
                            let max_pressure = raw
                                .specifications
                                .pen
                                .as_ref()
                                .map(|p| p.max_pressure)
                                .unwrap_or(2047)
                                .max(1);

                            let mut identifiers = Vec::new();
                            for id in raw.digitizer_identifiers {
                                if id.vendor_id < 0 || id.product_id < 0 {
                                    continue;
                                }
                                let feature_init_reports = id
                                    .feature_init_report
                                    .unwrap_or_default()
                                    .into_iter()
                                    .filter_map(|s| b64.decode(s.trim()).ok())
                                    .collect();
                                let output_init_reports = id
                                    .output_init_report
                                    .unwrap_or_default()
                                    .into_iter()
                                    .filter_map(|s| b64.decode(s.trim()).ok())
                                    .collect();

                                identifiers.push(DeviceMatchSpec {
                                    vendor_id: id.vendor_id as u16,
                                    product_id: id.product_id as u16,
                                    input_report_length: id.input_report_length,
                                    output_report_length: id.output_report_length,
                                    report_parser: id.report_parser,
                                    feature_init_reports,
                                    output_init_reports,
                                });
                            }

                            if !identifiers.is_empty() {
                                tablets.push(TabletProfile {
                                    name: raw.name,
                                    width_mm: dig.width,
                                    height_mm: dig.height,
                                    max_x: dig.max_x,
                                    max_y: dig.max_y,
                                    max_pressure,
                                    identifiers,
                                });
                            }
                        }
                    }
                }
            }
        }

        Self { tablets }
    }

    /// Finds the best matching tablet profile + device spec for a given HID interface.
    pub fn find_match(
        &self,
        vid: u16,
        pid: u16,
        input_report_len: u16,
    ) -> Option<(&TabletProfile, &DeviceMatchSpec)> {
        // Pass 1: exact VID, PID, and InputReportLength match
        for t in &self.tablets {
            for id in &t.identifiers {
                if id.vendor_id == vid && id.product_id == pid {
                    if id.input_report_length == Some(input_report_len as u32) {
                        return Some((t, id));
                    }
                }
            }
        }
        // Pass 2: VID & PID match where config doesn't restrict InputReportLength
        for t in &self.tablets {
            for id in &t.identifiers {
                if id.vendor_id == vid && id.product_id == pid && id.input_report_length.is_none() {
                    return Some((t, id));
                }
            }
        }
        None
    }
}
