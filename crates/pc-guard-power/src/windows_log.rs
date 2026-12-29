use std::ffi::c_void;

use anyhow::{Context, Result};
use windows::core::PCWSTR;
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_NO_MORE_ITEMS, WIN32_ERROR};
use windows::Win32::System::EventLog::{
    EvtClose, EvtNext, EvtQuery, EvtQueryChannelPath, EvtQueryReverseDirection, EvtRender,
    EvtRenderEventXml, EVT_HANDLE,
};

use crate::parser::{expected_provider, POWER_EVENT_IDS};
use crate::reader::RawEventLog;

pub struct WindowsEventLog {
    channel: String,
    event_ids: Vec<u32>,
}

impl WindowsEventLog {
    pub fn system() -> Self {
        Self {
            channel: "System".to_string(),
            event_ids: POWER_EVENT_IDS.to_vec(),
        }
    }

    pub fn new(channel: impl Into<String>, event_ids: Vec<u32>) -> Self {
        Self {
            channel: channel.into(),
            event_ids,
        }
    }
}

impl RawEventLog for WindowsEventLog {
    fn query_xml(&self) -> anyhow::Result<Vec<String>> {
        let Some(query) = build_xpath(&self.event_ids) else {
            return Ok(Vec::new());
        };
        query_channel(&self.channel, &query)
    }
}

fn build_xpath(event_ids: &[u32]) -> Option<String> {
    if event_ids.is_empty() {
        return None;
    }
    let conditions: Vec<String> = event_ids
        .iter()
        .map(|event_id| match expected_provider(*event_id) {
            Some(provider) => format!("(Provider[@Name='{provider}'] and EventID={event_id})"),
            None => format!("EventID={event_id}"),
        })
        .collect();
    Some(format!("*[System[({})]]", conditions.join(" or ")))
}

fn wide(value: &str) -> Vec<u16> {
    value.encode_utf16().chain(std::iter::once(0)).collect()
}

fn is_win32_error(error: &windows::core::Error, expected: WIN32_ERROR) -> bool {
    error.code() == expected.to_hresult()
}

struct OwnedEvtHandle(EVT_HANDLE);

impl Drop for OwnedEvtHandle {
    fn drop(&mut self) {
        unsafe {
            let _ = EvtClose(self.0);
        }
    }
}

fn query_channel(channel: &str, query: &str) -> Result<Vec<String>> {
    let channel_wide = wide(channel);
    let query_wide = wide(query);
    let flags = EvtQueryChannelPath.0 | EvtQueryReverseDirection.0;

    let query_handle = unsafe {
        EvtQuery(
            EVT_HANDLE::default(),
            PCWSTR(channel_wide.as_ptr()),
            PCWSTR(query_wide.as_ptr()),
            flags,
        )
    }
    .with_context(|| format!("falha ao consultar o canal {channel} do log de eventos"))?;
    let query_handle = OwnedEvtHandle(query_handle);

    let mut documents = Vec::new();
    loop {
        let mut handles = [0isize; 1];
        let mut returned = 0u32;
        let result = unsafe { EvtNext(query_handle.0, &mut handles, u32::MAX, 0, &mut returned) };
        match result {
            Ok(()) => {}
            Err(error) if is_win32_error(&error, ERROR_NO_MORE_ITEMS) => break,
            Err(error) => {
                return Err(error).with_context(|| {
                    format!("falha ao ler eventos do canal {channel} do log de eventos")
                });
            }
        }
        if returned == 0 {
            break;
        }
        for handle in handles.into_iter().take(returned as usize) {
            let event = OwnedEvtHandle(EVT_HANDLE(handle));
            documents.push(render_event_xml(event.0)?);
        }
    }

    Ok(documents)
}

fn render_event_xml(event: EVT_HANDLE) -> Result<String> {
    let mut buffer: Vec<u16> = Vec::new();
    let mut properties = 0u32;
    loop {
        let mut used = 0u32;
        let buffer_size = (buffer.len() * 2) as u32;
        let buffer_pointer = if buffer.is_empty() {
            None
        } else {
            Some(buffer.as_mut_ptr() as *mut c_void)
        };
        let result = unsafe {
            EvtRender(
                EVT_HANDLE::default(),
                event,
                EvtRenderEventXml.0,
                buffer_size,
                buffer_pointer,
                &mut used,
                &mut properties,
            )
        };
        match result {
            Ok(()) => {
                let units = (used as usize / 2).min(buffer.len());
                let text = String::from_utf16_lossy(&buffer[..units]);
                return Ok(text.trim_end_matches('\0').to_string());
            }
            Err(error) if is_win32_error(&error, ERROR_INSUFFICIENT_BUFFER) => {
                let needed = (used as usize).div_ceil(2).max(1);
                buffer = vec![0u16; needed];
            }
            Err(error) => {
                return Err(error).context("falha ao renderizar evento do log do Windows");
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xpath_associa_event_ids_aos_provedores_esperados() {
        let xpath = build_xpath(&POWER_EVENT_IDS).unwrap();

        assert!(
            xpath.contains("(Provider[@Name='Microsoft-Windows-Kernel-Power'] and EventID=41)"),
            "xpath sem o provedor do evento 41: {xpath}"
        );
        assert!(
            xpath.contains("(Provider[@Name='EventLog'] and EventID=6008)"),
            "xpath sem o provedor do evento 6008: {xpath}"
        );
        assert_eq!(build_xpath(&[]), None);
        let custom = build_xpath(&[999]).unwrap();
        assert!(custom.contains("EventID=999"));
        assert!(!custom.contains("Provider"));
    }
}
