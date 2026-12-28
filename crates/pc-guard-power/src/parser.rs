use chrono::{DateTime, Utc};
use pc_guard_core::ports::PowerEvent;
use thiserror::Error;

pub const POWER_EVENT_IDS: [u32; 2] = [41, 6008];
pub(crate) const KERNEL_POWER_PROVIDER: &str = "Microsoft-Windows-Kernel-Power";
pub(crate) const EVENTLOG_PROVIDER: &str = "EventLog";

pub(crate) fn expected_provider(event_id: u32) -> Option<&'static str> {
    match event_id {
        41 => Some(KERNEL_POWER_PROVIDER),
        6008 => Some(EVENTLOG_PROVIDER),
        _ => None,
    }
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ParseError {
    #[error("XML inválido: {0}")]
    InvalidXml(String),
    #[error("evento sem System/EventID")]
    MissingEventId,
    #[error("EventID inválido: {0}")]
    InvalidEventId(String),
    #[error("evento {0} sem System/EventRecordID")]
    MissingRecordId(u32),
    #[error("EventRecordID inválido: {0}")]
    InvalidRecordId(String),
    #[error("evento {0} com TimeCreated inválido: {1}")]
    InvalidTimestamp(u32, String),
}

pub fn parse_power_events(xml: &str) -> Result<Vec<PowerEvent>, ParseError> {
    parse_events(xml, &POWER_EVENT_IDS)
}

pub fn parse_events(xml: &str, event_ids: &[u32]) -> Result<Vec<PowerEvent>, ParseError> {
    let roots = parse_document(xml)?;
    let mut events = Vec::new();
    for element in collect_event_elements(roots) {
        if let Some(event) = extract_event(&element, event_ids)? {
            events.push(event);
        }
    }
    Ok(events)
}

/// Extrai os eventos válidos e devolve os erros de cada registro corrompido, sem abortar os demais.
pub fn parse_events_tolerant(
    xml: &str,
    event_ids: &[u32],
) -> (Vec<PowerEvent>, Vec<ParseError>) {
    let roots = match parse_document(xml) {
        Ok(roots) => roots,
        Err(error) => return (Vec::new(), vec![error]),
    };
    let mut events = Vec::new();
    let mut failures = Vec::new();
    for element in collect_event_elements(roots) {
        match extract_event(&element, event_ids) {
            Ok(Some(event)) => events.push(event),
            Ok(None) => {}
            Err(error) => failures.push(error),
        }
    }
    (events, failures)
}

fn collect_event_elements(roots: Vec<Element>) -> Vec<Element> {
    let mut elements = Vec::new();
    for root in roots {
        if root.local_name() == "Event" {
            elements.push(root);
        } else if root.local_name() == "Events" {
            elements.extend(collect_event_elements(root.children));
        }
    }
    elements
}

fn extract_event(event: &Element, event_ids: &[u32]) -> Result<Option<PowerEvent>, ParseError> {
    let system = event.child("System").ok_or(ParseError::MissingEventId)?;
    let event_id_element = system.child("EventID").ok_or(ParseError::MissingEventId)?;
    let event_id_text = event_id_element.trimmed_text();
    let event_id = event_id_text
        .parse::<u32>()
        .map_err(|_| ParseError::InvalidEventId(event_id_text.to_string()))?;

    if !event_ids.contains(&event_id) {
        return Ok(None);
    }

    if let Some(provider) = system
        .child("Provider")
        .and_then(|provider| provider.attr("Name"))
    {
        if let Some(expected) = expected_provider(event_id) {
            if provider != expected {
                return Ok(None);
            }
        }
    }

    let record_id_element = system
        .child("EventRecordID")
        .ok_or(ParseError::MissingRecordId(event_id))?;
    let record_id_text = record_id_element.trimmed_text();
    let record_id = record_id_text
        .parse::<u64>()
        .map_err(|_| ParseError::InvalidRecordId(record_id_text.to_string()))?;

    let time_created = system
        .child("TimeCreated")
        .ok_or_else(|| ParseError::InvalidTimestamp(event_id, "TimeCreated ausente".to_string()))?;
    let system_time = time_created.attr("SystemTime").ok_or_else(|| {
        ParseError::InvalidTimestamp(event_id, "SystemTime ausente".to_string())
    })?;
    let timestamp = DateTime::parse_from_rfc3339(system_time)
        .map(|parsed| parsed.with_timezone(&Utc))
        .map_err(|error| ParseError::InvalidTimestamp(event_id, format!("{system_time}: {error}")))?;

    let message = rendered_message(event).unwrap_or_else(|| compose_event_data_message(event));

    Ok(Some(PowerEvent {
        record_id,
        event_id,
        timestamp,
        message,
    }))
}

fn rendered_message(event: &Element) -> Option<String> {
    let message = event
        .child("RenderingInfo")?
        .child("Message")?
        .text
        .trim();
    if message.is_empty() {
        None
    } else {
        Some(message.to_string())
    }
}

fn compose_event_data_message(event: &Element) -> String {
    let Some(event_data) = event.child("EventData") else {
        return String::new();
    };
    let parts: Vec<String> = event_data
        .children
        .iter()
        .filter(|child| child.local_name() == "Data")
        .filter_map(|data| {
            let value = data.trimmed_text();
            if value.is_empty() {
                return None;
            }
            match data.attr("Name") {
                Some(name) if !name.trim().is_empty() => Some(format!("{}={value}", name.trim())),
                _ => Some(value.to_string()),
            }
        })
        .collect();
    parts.join("; ")
}

struct Element {
    name: String,
    attributes: Vec<(String, String)>,
    children: Vec<Element>,
    text: String,
}

impl Element {
    fn local_name(&self) -> &str {
        local_name(&self.name)
    }

    fn child(&self, name: &str) -> Option<&Element> {
        self.children
            .iter()
            .find(|child| child.local_name() == name)
    }

    fn attr(&self, name: &str) -> Option<&str> {
        self.attributes
            .iter()
            .find(|(key, _)| !is_namespace_declaration(key) && local_name(key) == name)
            .map(|(_, value)| value.as_str())
    }

    fn trimmed_text(&self) -> &str {
        self.text.trim()
    }
}

fn local_name(name: &str) -> &str {
    match name.rsplit_once(':') {
        Some((_, local)) => local,
        None => name,
    }
}

fn is_namespace_declaration(key: &str) -> bool {
    key == "xmlns" || key.starts_with("xmlns:")
}

fn invalid(message: impl Into<String>) -> ParseError {
    ParseError::InvalidXml(message.into())
}

fn parse_document(input: &str) -> Result<Vec<Element>, ParseError> {
    let mut parser = XmlReader { input, pos: 0 };
    let mut roots = Vec::new();
    let mut stack: Vec<Element> = Vec::new();

    while parser.pos < parser.input.len() {
        let rest = parser.rest();
        let Some(offset) = rest.find('<') else {
            let leftover = rest;
            if !leftover.trim().is_empty() {
                if let Some(parent) = stack.last_mut() {
                    parent.text.push_str(&decode_entities(leftover));
                } else {
                    return Err(invalid("texto solto fora de qualquer elemento"));
                }
            }
            break;
        };

        if offset > 0 {
            let text = &rest[..offset];
            if let Some(parent) = stack.last_mut() {
                parent.text.push_str(&decode_entities(text));
            } else if !text.trim().is_empty() {
                return Err(invalid("texto solto fora de qualquer elemento"));
            }
            parser.pos += offset;
        }

        let rest = parser.rest();
        if rest.starts_with("<!--") {
            let end = rest[4..]
                .find("-->")
                .ok_or_else(|| invalid("comentário XML sem fechamento"))?;
            parser.pos += 4 + end + 3;
        } else if rest.starts_with("<![CDATA[") {
            let end = rest[9..]
                .find("]]>")
                .ok_or_else(|| invalid("CDATA sem fechamento"))?;
            let content = &rest[9..9 + end];
            if let Some(parent) = stack.last_mut() {
                parent.text.push_str(content);
            } else if !content.trim().is_empty() {
                return Err(invalid("CDATA fora de qualquer elemento"));
            }
            parser.pos += 9 + end + 3;
        } else if rest.starts_with("<?") {
            let end = rest[2..]
                .find("?>")
                .ok_or_else(|| invalid("declaração XML sem fechamento"))?;
            parser.pos += 2 + end + 2;
        } else if rest.starts_with("<!") {
            let end = rest
                .find('>')
                .ok_or_else(|| invalid("declaração DOCTYPE sem fechamento"))?;
            parser.pos += end + 1;
        } else if rest.starts_with("</") {
            let end = rest
                .find('>')
                .ok_or_else(|| invalid("tag de fechamento sem '>'"))?;
            let name = rest[2..end].trim();
            if name.is_empty() {
                return Err(invalid("tag de fechamento sem nome"));
            }
            let Some(element) = stack.pop() else {
                return Err(invalid(format!("fechamento </{name}> sem abertura")));
            };
            if local_name(&element.name) != local_name(name) {
                return Err(invalid(format!(
                    "fechamento </{name}> não corresponde a <{}>",
                    element.name
                )));
            }
            match stack.last_mut() {
                Some(parent) => parent.children.push(element),
                None => roots.push(element),
            }
            parser.pos += end + 1;
        } else {
            let (element, self_closing) = parser.parse_open_tag()?;
            if self_closing {
                match stack.last_mut() {
                    Some(parent) => parent.children.push(element),
                    None => roots.push(element),
                }
            } else {
                stack.push(element);
            }
        }
    }

    if let Some(unclosed) = stack.last() {
        return Err(invalid(format!(
            "elemento <{}> sem fechamento",
            unclosed.name
        )));
    }

    Ok(roots)
}

struct XmlReader<'a> {
    input: &'a str,
    pos: usize,
}

impl<'a> XmlReader<'a> {
    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    /// Lê uma tag de abertura (posicionado em '<') e devolve o elemento e se é auto-fechada.
    fn parse_open_tag(&mut self) -> Result<(Element, bool), ParseError> {
        let rest = self.rest();
        let tag_end = find_tag_end(rest).ok_or_else(|| invalid("tag de abertura sem '>'"))?;
        let inner = &rest[1..tag_end];
        self.pos += tag_end + 1;

        let (inner, self_closing) = match inner.trim_end().strip_suffix('/') {
            Some(stripped) => (stripped, true),
            None => (inner, false),
        };
        let inner = inner.trim_start();
        if inner.is_empty() {
            return Err(invalid("tag sem nome"));
        }

        let name_end = inner
            .find(|c: char| c.is_whitespace())
            .unwrap_or(inner.len());
        let name = &inner[..name_end];
        if name.contains(['<', '>', '=', '"', '\'']) {
            return Err(invalid(format!("nome de tag inválido: {name}")));
        }

        let mut attributes = Vec::new();
        let mut cursor = inner[name_end..].trim_start();
        while !cursor.is_empty() {
            let attr_name_end = cursor
                .find(|c: char| c.is_whitespace() || c == '=')
                .unwrap_or(cursor.len());
            let attr_name = &cursor[..attr_name_end];
            if attr_name.is_empty() {
                return Err(invalid("atributo sem nome"));
            }
            cursor = cursor[attr_name_end..].trim_start();
            let Some(after_eq) = cursor.strip_prefix('=') else {
                return Err(invalid(format!("atributo {attr_name} sem '='")));
            };
            cursor = after_eq.trim_start();
            let Some(quote) = cursor.chars().next().filter(|c| *c == '"' || *c == '\'') else {
                return Err(invalid(format!("atributo {attr_name} sem aspas")));
            };
            let value_start = quote.len_utf8();
            let value_rest = &cursor[value_start..];
            let value_end = value_rest
                .find(quote)
                .ok_or_else(|| invalid(format!("atributo {attr_name} com aspas abertas")))?;
            let value = decode_entities(&value_rest[..value_end]);
            attributes.push((attr_name.to_string(), value));
            cursor = value_rest[value_end + quote.len_utf8()..].trim_start();
        }

        Ok((
            Element {
                name: name.to_string(),
                attributes,
                children: Vec::new(),
                text: String::new(),
            },
            self_closing,
        ))
    }
}

/// Encontra o '>' que fecha a tag, ignorando '>' dentro de valores entre aspas.
fn find_tag_end(text: &str) -> Option<usize> {
    let mut quote: Option<char> = None;
    for (index, ch) in text.char_indices().skip(1) {
        match quote {
            Some(active) => {
                if ch == active {
                    quote = None;
                }
            }
            None => match ch {
                '"' | '\'' => quote = Some(ch),
                '>' => return Some(index),
                _ => {}
            },
        }
    }
    None
}

fn decode_entities(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(index) = rest.find('&') {
        out.push_str(&rest[..index]);
        let after = &rest[index + 1..];
        if let Some(semicolon) = after.find(';') {
            if let Some(decoded) = decode_entity(&after[..semicolon]) {
                out.push(decoded);
                rest = &after[semicolon + 1..];
                continue;
            }
        }
        out.push('&');
        rest = after;
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<char> {
    match entity {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        _ => {
            let code = if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else if let Some(decimal) = entity.strip_prefix('#') {
                decimal.parse::<u32>().ok()?
            } else {
                return None;
            };
            char::from_u32(code)
        }
    }
}
