use std::process::Command;
use std::time::Duration;

use serde::Deserialize;
use serde_json::Value;

use crate::error::TelemetryError;

pub const DEFAULT_LHM_ENDPOINT: &str = "http://localhost:8085/data.json";
pub const DEFAULT_LHM_TIMEOUT: Duration = Duration::from_secs(2);
pub const DEFAULT_WMI_NAMESPACE: &str = r"root\LibreHardwareMonitor";
pub const DEFAULT_WMI_CLASS: &str = "Sensor";

#[derive(Debug, Clone, PartialEq)]
pub enum LhmTransport {
    Http {
        endpoint: String,
        timeout: Duration,
    },
    Wmi {
        namespace: String,
        class: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub struct LhmConfig {
    pub transport: LhmTransport,
}

impl LhmConfig {
    pub fn http(endpoint: impl Into<String>) -> Self {
        Self::http_with_timeout(endpoint, DEFAULT_LHM_TIMEOUT)
    }

    pub fn http_with_timeout(endpoint: impl Into<String>, timeout: Duration) -> Self {
        Self {
            transport: LhmTransport::Http {
                endpoint: endpoint.into(),
                timeout,
            },
        }
    }

    pub fn wmi(namespace: impl Into<String>, class: impl Into<String>) -> Self {
        Self {
            transport: LhmTransport::Wmi {
                namespace: namespace.into(),
                class: class.into(),
            },
        }
    }

    pub fn default_wmi() -> Self {
        Self::wmi(DEFAULT_WMI_NAMESPACE, DEFAULT_WMI_CLASS)
    }
}

impl Default for LhmConfig {
    fn default() -> Self {
        Self::http(DEFAULT_LHM_ENDPOINT)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct LhmReadings {
    pub cpu_temp_c: Option<f32>,
    pub gpu_temp_c: Option<f32>,
    pub fan_rpms: Vec<u32>,
}

pub trait LhmSource: Send + Sync {
    fn read(&self) -> Result<LhmReadings, TelemetryError>;
}

struct SensorLeaf {
    sensor_id: String,
    name: String,
    hardware: String,
    category: String,
    value_text: String,
}

#[derive(Debug, Deserialize)]
struct RawNode {
    #[serde(rename = "Text", alias = "text", default)]
    text: String,
    #[serde(rename = "Value", alias = "value", default)]
    value: Option<Value>,
    #[serde(rename = "Children", alias = "children", default)]
    children: Vec<RawNode>,
    #[serde(rename = "SensorId", alias = "sensorId", alias = "sensor_id", default)]
    sensor_id: String,
}

impl RawNode {
    fn value_text(&self) -> Option<String> {
        value_to_text(self.value.as_ref()?)
    }
}

fn value_to_text(value: &Value) -> Option<String> {
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Number(number) => Some(number.to_string()),
        _ => None,
    }
}

fn is_category(text_lower: &str) -> bool {
    matches!(
        text_lower,
        "temperatures"
            | "fans"
            | "powers"
            | "load"
            | "clocks"
            | "voltages"
            | "controls"
            | "throughput"
            | "data"
            | "memory"
            | "levels"
            | "factors"
    )
}

fn collect_lhm_leaves(node: &RawNode, hardware: &str, category: &str, out: &mut Vec<SensorLeaf>) {
    let text = node.text.trim();
    let text_lower = text.to_lowercase();

    if node.children.is_empty() {
        if let Some(value_text) = node.value_text() {
            out.push(SensorLeaf {
                sensor_id: node.sensor_id.clone(),
                name: text.to_string(),
                hardware: hardware.to_string(),
                category: category.to_string(),
                value_text,
            });
        }
        return;
    }

    let mut next_hardware = hardware.to_string();
    let mut next_category = category.to_string();
    if is_category(&text_lower) {
        next_category = text.to_string();
    } else if text_lower != "sensor" && text_lower != "pc" {
        next_hardware = text.to_string();
    }

    for child in &node.children {
        collect_lhm_leaves(child, &next_hardware, &next_category, out);
    }
}

/// Interpreta o JSON de `data.json` do servidor web do LibreHardwareMonitor.
pub fn parse_lhm_json(raw: &str) -> Result<LhmReadings, TelemetryError> {
    let root: RawNode = serde_json::from_str(raw)
        .map_err(|err| TelemetryError::Json(format!("JSON inválido: {err}")))?;
    let mut leaves = Vec::new();
    collect_lhm_leaves(&root, "", "", &mut leaves);
    Ok(summarize_sensors(&leaves))
}

#[derive(Debug, Deserialize)]
struct WmiSensorRow {
    #[serde(rename = "Identifier", alias = "identifier", default)]
    identifier: String,
    #[serde(rename = "Name", alias = "name", default)]
    name: String,
    #[serde(
        rename = "SensorType",
        alias = "sensorType",
        alias = "sensor_type",
        default
    )]
    sensor_type: String,
    #[serde(rename = "Value", alias = "value", default)]
    value: Option<Value>,
    #[serde(
        rename = "InstanceName",
        alias = "instanceName",
        alias = "instance_name",
        default
    )]
    instance_name: String,
}

/// Interpreta a saída JSON de uma consulta WMI/CIM à classe de sensores do LHM.
pub fn parse_wmi_json(raw: &str) -> Result<LhmReadings, TelemetryError> {
    if raw.trim().is_empty() {
        return Ok(LhmReadings::default());
    }

    let root: Value = serde_json::from_str(raw)
        .map_err(|err| TelemetryError::Json(format!("JSON WMI inválido: {err}")))?;
    let rows: Vec<WmiSensorRow> = match root {
        Value::Array(items) => items
            .into_iter()
            .map(|item| {
                serde_json::from_value(item)
                    .map_err(|err| TelemetryError::Json(format!("linha WMI inválida: {err}")))
            })
            .collect::<Result<_, _>>()?,
        Value::Object(_) => vec![serde_json::from_value(root)
            .map_err(|err| TelemetryError::Json(format!("linha WMI inválida: {err}")))?],
        Value::Null => Vec::new(),
        _ => {
            return Err(TelemetryError::Json(
                "JSON WMI deve ser um objeto ou uma lista de sensores".to_string(),
            ))
        }
    };

    let leaves = rows
        .into_iter()
        .filter_map(|row| {
            let value_text = value_to_text(row.value.as_ref()?)?;
            let category = match row.sensor_type.to_lowercase().as_str() {
                "temperature" => "Temperatures".to_string(),
                "fan" => "Fans".to_string(),
                other => other.to_string(),
            };
            Some(SensorLeaf {
                sensor_id: row.identifier,
                name: row.name,
                hardware: row.instance_name,
                category,
                value_text,
            })
        })
        .collect::<Vec<_>>();

    Ok(summarize_sensors(&leaves))
}

fn summarize_sensors(leaves: &[SensorLeaf]) -> LhmReadings {
    let mut cpu: Option<(i32, f32)> = None;
    let mut gpu: Option<(i32, f32)> = None;
    let mut fan_rpms = Vec::new();

    for leaf in leaves {
        let Some(value) = parse_number(&leaf.value_text) else {
            continue;
        };
        if !value.is_finite() {
            continue;
        }

        let id = leaf.sensor_id.to_lowercase();
        let name = leaf.name.to_lowercase();
        let hardware = leaf.hardware.to_lowercase();
        let category = leaf.category.to_lowercase();
        let value_lower = leaf.value_text.to_lowercase();

        let fan_like = category.contains("fan")
            || id.contains("/fan/")
            || id.contains("/fan_")
            || value_lower.contains("rpm");
        if fan_like {
            if value >= 0.0 && value <= u32::MAX as f64 {
                fan_rpms.push(value.round() as u32);
            }
            continue;
        }

        let temp_like = category.contains("temperature")
            || id.contains("/temperature/")
            || value_lower.contains("°c")
            || value_lower.contains("ºc");
        if !temp_like {
            continue;
        }

        let is_gpu = id.contains("gpu")
            || hardware.contains("gpu")
            || hardware.contains("nvidia")
            || hardware.contains("geforce")
            || hardware.contains("radeon");
        let is_cpu = id.contains("cpu")
            || hardware.contains("cpu")
            || hardware.contains("ryzen")
            || hardware.contains("intel")
            || hardware.contains("threadripper")
            || hardware.contains("epyc")
            || name.contains("cpu");

        let temp_c = value as f32;
        if is_gpu && !is_cpu {
            consider_best(&mut gpu, gpu_score(&name), temp_c);
        } else if is_cpu && !is_gpu {
            consider_best(&mut cpu, cpu_score(&id, &name), temp_c);
        } else if is_gpu && is_cpu {
            if id.contains("gpu") {
                consider_best(&mut gpu, gpu_score(&name), temp_c);
            } else if id.contains("cpu") {
                consider_best(&mut cpu, cpu_score(&id, &name), temp_c);
            }
        }
    }

    LhmReadings {
        cpu_temp_c: cpu.map(|(_, temp)| temp),
        gpu_temp_c: gpu.map(|(_, temp)| temp),
        fan_rpms,
    }
}

fn consider_best(best: &mut Option<(i32, f32)>, score: i32, temp_c: f32) {
    match best {
        Some((current_score, _)) if *current_score >= score => {}
        _ => *best = Some((score, temp_c)),
    }
}

fn cpu_score(id: &str, name: &str) -> i32 {
    if name.contains("package") {
        100
    } else if name.contains("tctl") || name.contains("tdie") || name.contains("t die") {
        85
    } else if name.contains("core average") {
        60
    } else if name.contains("core") {
        50
    } else if id.contains("cpu") {
        20
    } else {
        10
    }
}

fn gpu_score(name: &str) -> i32 {
    if name.contains("gpu core") {
        100
    } else if name == "gpu" || name.contains("gpu temperature") {
        90
    } else if name.contains("core") {
        70
    } else if name.contains("hot spot") {
        20
    } else if name.contains("memory") {
        15
    } else {
        10
    }
}

fn parse_number(text: &str) -> Option<f64> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }

    let mut token = String::new();
    for (index, ch) in trimmed.chars().enumerate() {
        let allowed_sign = (ch == '-' || ch == '+') && index == 0;
        if ch.is_ascii_digit() || ch == '.' || ch == ',' || allowed_sign {
            token.push(ch);
        } else {
            break;
        }
    }
    if token.is_empty() {
        return None;
    }

    normalize_decimal(&token).parse::<f64>().ok()
}

fn normalize_decimal(token: &str) -> String {
    match (token.rfind('.'), token.rfind(',')) {
        (Some(dot), Some(comma)) => {
            if comma > dot {
                token.replace('.', "").replace(',', ".")
            } else {
                token.replace(',', "")
            }
        }
        (None, Some(_)) => token.replace(',', "."),
        _ => token.to_string(),
    }
}

pub struct LhmHttpClient {
    endpoint: String,
    client: reqwest::blocking::Client,
}

impl LhmHttpClient {
    pub fn new(endpoint: impl Into<String>) -> Result<Self, TelemetryError> {
        Self::with_timeout(endpoint, DEFAULT_LHM_TIMEOUT)
    }

    pub fn with_timeout(
        endpoint: impl Into<String>,
        timeout: Duration,
    ) -> Result<Self, TelemetryError> {
        let client = reqwest::blocking::Client::builder()
            .timeout(timeout)
            .build()
            .map_err(|err| TelemetryError::Http(err.to_string()))?;
        Ok(Self {
            endpoint: endpoint.into(),
            client,
        })
    }

    pub fn endpoint(&self) -> &str {
        &self.endpoint
    }
}

impl LhmSource for LhmHttpClient {
    fn read(&self) -> Result<LhmReadings, TelemetryError> {
        let response = self
            .client
            .get(&self.endpoint)
            .send()
            .map_err(|err| TelemetryError::Http(err.to_string()))?
            .error_for_status()
            .map_err(|err| TelemetryError::Http(err.to_string()))?;
        let body = response
            .text()
            .map_err(|err| TelemetryError::Http(err.to_string()))?;
        parse_lhm_json(&body)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WmiLhmClient {
    namespace: String,
    class: String,
}

impl WmiLhmClient {
    pub fn new(namespace: impl Into<String>, class: impl Into<String>) -> Self {
        Self {
            namespace: namespace.into(),
            class: class.into(),
        }
    }

    pub fn default_lhm() -> Self {
        Self::new(DEFAULT_WMI_NAMESPACE, DEFAULT_WMI_CLASS)
    }

    pub fn namespace(&self) -> &str {
        &self.namespace
    }

    pub fn class(&self) -> &str {
        &self.class
    }

    fn powershell_script(&self) -> String {
        let namespace = self.namespace.replace('\'', "''");
        let class = self.class.replace('\'', "''");
        format!(
            "$ErrorActionPreference = 'Stop'; Get-CimInstance -Namespace '{namespace}' -ClassName '{class}' | Select-Object Identifier,Name,SensorType,Value,InstanceName | ConvertTo-Json -Compress"
        )
    }
}

impl LhmSource for WmiLhmClient {
    fn read(&self) -> Result<LhmReadings, TelemetryError> {
        let script = self.powershell_script();
        let output = Command::new("powershell.exe")
            .args(["-NoProfile", "-NonInteractive", "-Command", &script])
            .output()
            .map_err(|err| {
                TelemetryError::Wmi(format!("não foi possível executar o PowerShell: {err}"))
            })?;
        if !output.status.success() {
            let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
            return Err(TelemetryError::Wmi(format!(
                "PowerShell retornou {}: {}",
                output.status, stderr
            )));
        }
        let stdout = String::from_utf8_lossy(&output.stdout);
        parse_wmi_json(&stdout)
    }
}
