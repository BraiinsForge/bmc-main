// Copyright (C) 2026  Braiins Forge s.r.o.
//
// This program is free software: you can redistribute it and/or modify
// it under the terms of the GNU General Public License as published by
// the Free Software Foundation, either version 3 of the License, or
// (at your option) any later version.
//
// This program is distributed in the hope that it will be useful,
// but WITHOUT ANY WARRANTY; without even the implied warranty of
// MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE.  See the
// GNU General Public License for more details.
//
// You should have received a copy of the GNU General Public License
// along with this program.  If not, see <https://www.gnu.org/licenses/>.
//
// Braiins Systems s.r.o. and Braiins Forge s.r.o. each reserve the right
// to grant any party a license to this program, or any part thereof,
// under any terms, and such a grant shall be considered distinct from
// the grant above.

//! Data- and persistence-focused guest imports.

use anyhow::{Result, bail};
use bmc_wasm_protocol::json::{self, JsonKind};
use bmc_wasm_protocol::time::{parse_calendar_date, parse_datetime, strftime_utc, wall_clock};
use bmc_wasm_protocol::xml::XmlDocumentIndex;
use bmc_wasm_protocol::{JsonId, XmlId};
use wasmi::{Caller, Extern, Linker};

use crate::host_api::HostState;

use super::super::memory::{read_bytes, read_string, write_to_wasm};
use super::super::time::{expand_rrule_impl, tz_convert_legacy_wire};

pub(super) fn register(linker: &mut Linker<HostState>) -> Result<()> {
    register_kv_write_imports(linker)?;
    register_kv_get_import(linker)?;
    register_cache_imports(linker)?;
    register_log_import(linker)?;
    register_json_parse_import(linker)?;
    register_json_string_import(linker)?;
    register_json_numeric_imports(linker)?;
    register_json_bool_import(linker)?;
    register_json_shape_imports(linker)?;
    register_date_imports(linker)?;
    register_xml_imports(linker)?;
    register_rrule_import(linker)?;
    register_timezone_import(linker)?;
    register_fuel_import(linker)?;
    register_profile_section_import(linker)?;
    Ok(())
}

fn register_kv_write_imports(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_kv_set",
        |mut caller: Caller<'_, HostState>,
         key_ptr: u32,
         key_len: u32,
         val_ptr: u32,
         val_len: u32| {
            let key = read_string(&caller, key_ptr, key_len);
            let val = read_bytes(&caller, val_ptr, val_len);
            let (Some(key), Some(val)) = (key, val) else {
                return;
            };
            if let Err(e) = validate_kv_key(&key) {
                tracing::warn!("kv_set rejected key: {e}");
                return;
            }

            let state = caller.data_mut();
            state.kv_cache.insert(key.clone(), val.clone());

            if let Some(ref base) = state.kv_store_path {
                let dir = base.clone();
                if let Err(e) = std::fs::create_dir_all(&dir) {
                    tracing::warn!("kv_set: failed to create dir: {e}");
                    return;
                }
                let path = match kv_disk_path(&dir, &key) {
                    Ok(path) => path,
                    Err(e) => {
                        tracing::warn!("kv_set rejected key: {e}");
                        return;
                    }
                };
                if let Err(e) = std::fs::write(&path, &val) {
                    tracing::warn!("kv_set: failed to write {}: {e}", path.display());
                }
            }
        },
    )?;

    linker.func_wrap(
        "env",
        "host_kv_delete",
        |mut caller: Caller<'_, HostState>, key_ptr: u32, key_len: u32| {
            let Some(key) = read_string(&caller, key_ptr, key_len) else {
                return;
            };
            if let Err(e) = validate_kv_key(&key) {
                tracing::warn!("kv_delete rejected key: {e}");
                return;
            }

            let state = caller.data_mut();
            state.kv_cache.remove(&key);

            if let Some(ref base) = state.kv_store_path {
                let path = match kv_disk_path(base, &key) {
                    Ok(path) => path,
                    Err(e) => {
                        tracing::warn!("kv_delete rejected key: {e}");
                        return;
                    }
                };
                let _ = std::fs::remove_file(&path);
            }
        },
    )?;

    Ok(())
}

fn register_kv_get_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_kv_get",
        |mut caller: Caller<'_, HostState>,
         key_ptr: u32,
         key_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> i32 {
            let Some(key) = read_string(&caller, key_ptr, key_len) else {
                return -1;
            };
            if let Err(e) = validate_kv_key(&key) {
                tracing::warn!("kv_get rejected key: {e}");
                return -1;
            }

            let state = caller.data_mut();

            if let Some(val) = state.kv_cache.get(&key) {
                let val_len = i32::try_from(val.len()).unwrap_or(i32::MAX);
                if out_cap > 0 && out_cap as usize >= val.len() {
                    let val = val.clone();
                    let memory = caller.get_export("memory").and_then(Extern::into_memory);
                    if let Some(memory) = memory {
                        let mem = memory.data_mut(&mut caller);
                        let start = out_ptr as usize;
                        let end = start + val.len();
                        if end <= mem.len() {
                            mem[start..end].copy_from_slice(&val);
                        }
                    }
                }
                return val_len;
            }

            if let Some(ref base) = state.kv_store_path.clone() {
                let path = match kv_disk_path(base, &key) {
                    Ok(path) => path,
                    Err(e) => {
                        tracing::warn!("kv_get rejected key: {e}");
                        return -1;
                    }
                };
                if let Ok(val) = std::fs::read(&path) {
                    let val_len = i32::try_from(val.len()).unwrap_or(i32::MAX);
                    state.kv_cache.insert(key, val.clone());
                    if out_cap > 0 && out_cap as usize >= val.len() {
                        let memory = caller.get_export("memory").and_then(Extern::into_memory);
                        if let Some(memory) = memory {
                            let mem = memory.data_mut(&mut caller);
                            let start = out_ptr as usize;
                            let end = start + val.len();
                            if end <= mem.len() {
                                mem[start..end].copy_from_slice(&val);
                            }
                        }
                    }
                    return val_len;
                }
            }

            -1
        },
    )?;

    Ok(())
}

// Flash blob cache, curried per widget instance; `get` returns the `DiskCache` record verbatim.
#[expect(
    clippy::too_many_lines,
    reason = "the paired cache put/get imports register most clearly together"
)]
fn register_cache_imports(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_cache_put",
        |caller: Caller<'_, HostState>,
         tag_ptr: u32,
         tag_len: u32,
         meta_ptr: u32,
         meta_len: u32,
         bytes_ptr: u32,
         bytes_len: u32| {
            let Some(tag) = read_string(&caller, tag_ptr, tag_len) else {
                return;
            };
            if let Err(e) = validate_kv_key(&tag) {
                tracing::warn!("cache_put rejected tag: {e}");
                return;
            }
            let state = caller.data();
            let Some(cache) = state.asset_cache.as_ref() else {
                return;
            };
            // Reject an over-cap entry by its declared sizes before copying the
            // payload out of guest memory.
            if !cache.accepts_entry(meta_len as usize, bytes_len as usize) {
                tracing::warn!(
                    meta_len,
                    bytes_len,
                    "cache_put rejected: entry over bucket cap"
                );
                return;
            }
            let (Some(meta), Some(bytes)) = (
                read_bytes(&caller, meta_ptr, meta_len),
                read_bytes(&caller, bytes_ptr, bytes_len),
            ) else {
                return;
            };
            // `saved_at` rides the injected clock so hermetic replay is deterministic.
            let saved_at = u64::try_from(state.system_time.timestamp_millis()).unwrap_or(0);
            if let Err(e) = cache.put(&tag, saved_at, &meta, &bytes) {
                tracing::warn!("cache_put failed for {tag}: {e}");
            }
        },
    )?;

    linker.func_wrap(
        "env",
        "host_cache_get",
        |mut caller: Caller<'_, HostState>,
         tag_ptr: u32,
         tag_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> i32 {
            let Some(tag) = read_string(&caller, tag_ptr, tag_len) else {
                return -1;
            };
            if let Err(e) = validate_kv_key(&tag) {
                tracing::warn!("cache_get rejected tag: {e}");
                return -1;
            }
            let record = {
                let state = caller.data();
                let Some(cache) = state.asset_cache.as_ref() else {
                    return -1;
                };
                let Some(blob) = cache.get(&tag) else {
                    return -1;
                };
                let meta = blob.metadata();
                let bytes = blob.bytes();
                let mut record = Vec::with_capacity(12 + meta.len() + bytes.len());
                record.extend_from_slice(&blob.saved_at.to_le_bytes());
                let meta_len = u32::try_from(meta.len()).unwrap_or(u32::MAX);
                record.extend_from_slice(&meta_len.to_le_bytes());
                record.extend_from_slice(meta);
                record.extend_from_slice(bytes);
                record
            };

            let needed = i32::try_from(record.len()).unwrap_or(i32::MAX);
            if out_cap == 0 || (out_cap as usize) < record.len() {
                return needed;
            }
            let memory = caller.get_export("memory").and_then(Extern::into_memory);
            if let Some(memory) = memory {
                let mem = memory.data_mut(&mut caller);
                let start = out_ptr as usize;
                if let Some(end) = start.checked_add(record.len())
                    && end <= mem.len()
                {
                    mem[start..end].copy_from_slice(&record);
                }
            }
            needed
        },
    )?;

    linker.func_wrap(
        "env",
        "host_cache_evict",
        |caller: Caller<'_, HostState>, tag_ptr: u32, tag_len: u32| {
            let Some(tag) = read_string(&caller, tag_ptr, tag_len) else {
                return;
            };
            if validate_kv_key(&tag).is_err() {
                return;
            }
            let state = caller.data();
            if let Some(cache) = state.asset_cache.as_ref() {
                cache.evict(&tag);
            }
        },
    )?;

    register_cache_stat_import(linker)?;

    Ok(())
}

// Freshness peek: returns `[saved_at u64 | metadata]` with no payload bytes, so a
// widget can check identity + TTL without pulling the blob into wasm.
fn register_cache_stat_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_cache_stat",
        |mut caller: Caller<'_, HostState>,
         tag_ptr: u32,
         tag_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> i32 {
            let Some(tag) = read_string(&caller, tag_ptr, tag_len) else {
                return -1;
            };
            if let Err(e) = validate_kv_key(&tag) {
                tracing::warn!("cache_stat rejected tag: {e}");
                return -1;
            }
            let record = {
                let state = caller.data();
                let Some(cache) = state.asset_cache.as_ref() else {
                    return -1;
                };
                let Some(blob) = cache.get(&tag) else {
                    return -1;
                };
                let meta = blob.metadata();
                let mut record = Vec::with_capacity(8 + meta.len());
                record.extend_from_slice(&blob.saved_at.to_le_bytes());
                record.extend_from_slice(meta);
                record
            };
            let needed = i32::try_from(record.len()).unwrap_or(i32::MAX);
            if out_cap == 0 || (out_cap as usize) < record.len() {
                return needed;
            }
            let memory = caller.get_export("memory").and_then(Extern::into_memory);
            if let Some(memory) = memory {
                let mem = memory.data_mut(&mut caller);
                let start = out_ptr as usize;
                if let Some(end) = start.checked_add(record.len())
                    && end <= mem.len()
                {
                    mem[start..end].copy_from_slice(&record);
                }
            }
            needed
        },
    )?;
    Ok(())
}

/// The level a guest's `host_log` number names, as the SDK's
/// `log::level` numbers them; anything past them is an error.
fn guest_log_level(level: u32) -> tracing::Level {
    match level {
        0 => tracing::Level::DEBUG,
        1 => tracing::Level::INFO,
        2 => tracing::Level::WARN,
        _ => tracing::Level::ERROR,
    }
}

fn register_log_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_log",
        |mut caller: Caller<'_, HostState>, ptr: u32, len: u32, level: u32| {
            let Some(msg) = read_string(&caller, ptr, len) else {
                return;
            };
            caller
                .data_mut()
                .log_guest_line(guest_log_level(level), &msg);
        },
    )?;

    Ok(())
}

fn register_json_parse_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_json_parse",
        |mut caller: Caller<'_, HostState>, body_ptr: u32, body_len: u32| -> u32 {
            let Some(bytes) = read_bytes(&caller, body_ptr, body_len) else {
                return 0;
            };

            let Some(value) = json::parse(&bytes) else {
                return 0;
            };

            let state = caller.data_mut();
            let doc_id = JsonId::alloc(&mut state.next_json_id);
            state.json_docs.insert(doc_id, value);
            doc_id.to_wire()
        },
    )?;

    linker.func_wrap(
        "env",
        "host_json_free",
        |mut caller: Caller<'_, HostState>, doc_id: u32| {
            let Some(doc_id) = JsonId::from_wire(doc_id) else {
                return;
            };
            caller.data_mut().json_docs.remove(&doc_id);
        },
    )?;

    Ok(())
}

fn register_json_string_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_json_get_str",
        |mut caller: Caller<'_, HostState>,
         doc_id: u32,
         path_ptr: u32,
         path_len: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            let Some(path) = read_string(&caller, path_ptr, path_len) else {
                return -1;
            };
            let Some(doc_id) = JsonId::from_wire(doc_id) else {
                return -1;
            };

            let result = {
                let state = caller.data();
                let Some(doc) = state.json_docs.get(&doc_id) else {
                    return -1;
                };
                let Some(s) = json::str_at(doc, &path) else {
                    // A value that is there but not a string answers `-2`, apart from absence.
                    return if json::kind_at(doc, &path).is_some() {
                        -2
                    } else {
                        -1
                    };
                };
                s.to_owned()
            };

            write_to_wasm(&mut caller, &result, out_ptr, out_len)
        },
    )?;

    Ok(())
}

fn register_json_numeric_imports(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_json_get_i64",
        |caller: Caller<'_, HostState>, doc_id: u32, path_ptr: u32, path_len: u32| -> i64 {
            let Some(path) = read_string(&caller, path_ptr, path_len) else {
                return i64::MIN;
            };
            let Some(doc_id) = JsonId::from_wire(doc_id) else {
                return i64::MIN;
            };
            let state = caller.data();
            let Some(doc) = state.json_docs.get(&doc_id) else {
                return i64::MIN;
            };
            json::i64_at(doc, &path).unwrap_or(i64::MIN)
        },
    )?;

    linker.func_wrap(
        "env",
        "host_json_get_f64",
        |caller: Caller<'_, HostState>, doc_id: u32, path_ptr: u32, path_len: u32| -> f64 {
            let Some(path) = read_string(&caller, path_ptr, path_len) else {
                return f64::NAN;
            };
            let Some(doc_id) = JsonId::from_wire(doc_id) else {
                return f64::NAN;
            };
            let state = caller.data();
            let Some(doc) = state.json_docs.get(&doc_id) else {
                return f64::NAN;
            };
            json::f64_at(doc, &path).unwrap_or(f64::NAN)
        },
    )?;

    Ok(())
}

fn register_json_bool_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_json_get_bool",
        |caller: Caller<'_, HostState>, doc_id: u32, path_ptr: u32, path_len: u32| -> i32 {
            let Some(path) = read_string(&caller, path_ptr, path_len) else {
                return -1;
            };
            let Some(doc_id) = JsonId::from_wire(doc_id) else {
                return -1;
            };
            let state = caller.data();
            let Some(doc) = state.json_docs.get(&doc_id) else {
                return -1;
            };
            json::bool_at(doc, &path).map_or(-1, i32::from)
        },
    )?;

    Ok(())
}

/// `-1` is absent — an unknown document counts,
/// so a failed parse and a missing pointer read the same.
fn json_kind_impl(doc: Option<&json::Value>, path: &str) -> i32 {
    doc.and_then(|doc| json::kind_at(doc, path))
        .map_or(-1, JsonKind::to_wire)
}

/// - `-1` for anything without a length
/// - empty container reads `0`
/// - absent one reads `-1`.
fn json_len_impl(doc: Option<&json::Value>, path: &str) -> i32 {
    doc.and_then(|doc| json::len_at(doc, path))
        .map_or(-1, |len| i32::try_from(len).unwrap_or(i32::MAX))
}

fn register_json_shape_imports(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_json_kind",
        |caller: Caller<'_, HostState>, doc_id: u32, path_ptr: u32, path_len: u32| -> i32 {
            let Some(path) = read_string(&caller, path_ptr, path_len) else {
                return -1;
            };
            let Some(doc_id) = JsonId::from_wire(doc_id) else {
                return -1;
            };
            json_kind_impl(caller.data().json_docs.get(&doc_id), &path)
        },
    )?;

    linker.func_wrap(
        "env",
        "host_json_len",
        |caller: Caller<'_, HostState>, doc_id: u32, path_ptr: u32, path_len: u32| -> i32 {
            let Some(path) = read_string(&caller, path_ptr, path_len) else {
                return -1;
            };
            let Some(doc_id) = JsonId::from_wire(doc_id) else {
                return -1;
            };
            json_len_impl(caller.data().json_docs.get(&doc_id), &path)
        },
    )?;

    Ok(())
}

fn register_date_imports(linker: &mut Linker<HostState>) -> Result<()> {
    // Widgets from protocol 0.5 and earlier import this parser as `host_parse_date`.
    // Both names resolve here, since the published SDK leaves binaries
    // nobody can rebuild importing the old one.
    // `host_bitmap_sample` keeps its retired name for the same reason.
    for import in ["host_parse_datetime", "host_parse_date"] {
        linker.func_wrap(
            "env",
            import,
            |caller: Caller<'_, HostState>, str_ptr: u32, str_len: u32| -> i64 {
                let Some(s) = read_string(&caller, str_ptr, str_len) else {
                    return i64::MIN;
                };
                parse_datetime(&s).unwrap_or(i64::MIN)
            },
        )?;
    }

    // Separate from the timestamp parser above rather than a fallback in it:
    // a date names a day, so turning one into an instant would mean inventing
    // a time, and converting that into a zone behind UTC lands on the day before.
    linker.func_wrap(
        "env",
        "host_parse_calendar_date",
        |mut caller: Caller<'_, HostState>, str_ptr: u32, str_len: u32, out_ptr: u32| -> i32 {
            let Some(s) = read_string(&caller, str_ptr, str_len) else {
                return -1;
            };
            let Some(date) = parse_calendar_date(&s) else {
                return -1;
            };
            write_bytes(&mut caller, out_ptr, &date.to_wire())
        },
    )?;

    linker.func_wrap(
        "env",
        "host_format_date",
        |mut caller: Caller<'_, HostState>,
         timestamp: i64,
         fmt_ptr: u32,
         fmt_len: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            let Some(fmt) = read_string(&caller, fmt_ptr, fmt_len) else {
                return -1;
            };
            let Some(formatted) = strftime_utc(timestamp, &fmt) else {
                return -1;
            };
            write_to_wasm(&mut caller, &formatted, out_ptr, out_len)
        },
    )?;

    Ok(())
}

fn register_xml_imports(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_xml_parse",
        |mut caller: Caller<'_, HostState>, body_ptr: u32, body_len: u32| -> u32 {
            let Some(bytes) = read_bytes(&caller, body_ptr, body_len) else {
                return 0;
            };

            let Some(xml_index) = XmlDocumentIndex::parse(&bytes) else {
                return 0;
            };

            let state = caller.data_mut();
            let doc_id = XmlId::alloc(&mut state.next_xml_id);
            state.xml_indices.insert(doc_id, xml_index);
            doc_id.to_wire()
        },
    )?;

    linker.func_wrap(
        "env",
        "host_xml_get_str",
        |mut caller: Caller<'_, HostState>,
         doc_id: u32,
         path_ptr: u32,
         path_len: u32,
         out_ptr: u32,
         out_len: u32|
         -> i32 {
            let Some(path) = read_string(&caller, path_ptr, path_len) else {
                return -1;
            };
            let Some(doc_id) = XmlId::from_wire(doc_id) else {
                return -1;
            };

            let result = {
                let state = caller.data();
                xml_lookup_text(&state.xml_indices, doc_id, &path)
            };

            let Some(text) = result else {
                return -1;
            };
            write_to_wasm(&mut caller, &text, out_ptr, out_len)
        },
    )?;

    linker.func_wrap(
        "env",
        "host_xml_get_f64",
        |caller: Caller<'_, HostState>, doc_id: u32, path_ptr: u32, path_len: u32| -> f64 {
            let Some(path) = read_string(&caller, path_ptr, path_len) else {
                return f64::NAN;
            };
            let Some(doc_id) = XmlId::from_wire(doc_id) else {
                return f64::NAN;
            };

            caller
                .data()
                .xml_indices
                .get(&doc_id)
                .and_then(|index| index.get_f64(&path))
                .unwrap_or(f64::NAN)
        },
    )?;

    linker.func_wrap(
        "env",
        "host_xml_free",
        |mut caller: Caller<'_, HostState>, doc_id: u32| {
            let Some(doc_id) = XmlId::from_wire(doc_id) else {
                return;
            };
            caller.data_mut().xml_indices.remove(&doc_id);
        },
    )?;

    Ok(())
}

fn register_rrule_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_expand_rrule",
        |mut caller: Caller<'_, HostState>,
         input_ptr: u32,
         input_len: u32,
         out_ptr: u32,
         out_cap: u32|
         -> i32 {
            let Some(input_bytes) = read_bytes(&caller, input_ptr, input_len) else {
                return -1;
            };

            let timestamps = expand_rrule_impl(&input_bytes);
            let needed = timestamps.len() * 8;
            let needed_i32 = i32::try_from(needed).unwrap_or(i32::MAX);

            if out_cap == 0 {
                return needed_i32;
            }

            if (out_cap as usize) < needed {
                return needed_i32;
            }

            let memory = caller.get_export("memory").and_then(Extern::into_memory);
            if let Some(memory) = memory {
                let data = memory.data_mut(&mut caller);
                let start = out_ptr as usize;
                for (i, &ts) in timestamps.iter().enumerate() {
                    let offset = start + i * 8;
                    if offset + 8 <= data.len() {
                        data[offset..offset + 8].copy_from_slice(&ts.to_le_bytes());
                    }
                }
            }
            needed_i32
        },
    )?;

    Ok(())
}

// Remaining guest fuel (instruction budget) for the current frame. The SDK's
// `profile` facility reads this around a span to attribute instruction count —
// a hardware-independent cost — to a section. Always registered; widgets only
// import it when built with the SDK `profiling` feature.
fn register_fuel_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_fuel_remaining",
        |caller: Caller<'_, HostState>| -> u64 { caller.get_fuel().unwrap_or(0) },
    )?;

    Ok(())
}

/// Accumulates a guest `(section, fuel)` pair into the current frame's tally.
fn register_profile_section_import(linker: &mut Linker<HostState>) -> Result<()> {
    linker.func_wrap(
        "env",
        "host_profile_section",
        |mut caller: Caller<'_, HostState>, name_ptr: u32, name_len: u32, fuel: u64| {
            let Some(name) = read_string(&caller, name_ptr, name_len) else {
                return;
            };
            *caller.data_mut().profile_sections.entry(name).or_default() += fuel;
        },
    )?;

    Ok(())
}

fn register_timezone_import(linker: &mut Linker<HostState>) -> Result<()> {
    // The layout changed, not just the name, so the aliasing above will not do.
    // 0.5 binaries decode 20 bytes here — `tz_convert_legacy_wire` produces them,
    // and the 8-byte wire answers to its own name below.
    linker.func_wrap(
        "env",
        "host_tz_convert",
        |mut caller: Caller<'_, HostState>,
         unix_secs: i64,
         tz_ptr: u32,
         tz_len: u32,
         out_ptr: u32|
         -> i32 {
            let Some(tz_name) = read_string(&caller, tz_ptr, tz_len) else {
                return -1;
            };

            let Some(buf) = tz_convert_legacy_wire(unix_secs, &tz_name) else {
                return -1;
            };
            write_bytes(&mut caller, out_ptr, &buf)
        },
    )?;

    linker.func_wrap(
        "env",
        "host_tz_wall_clock",
        |mut caller: Caller<'_, HostState>,
         unix_secs: i64,
         tz_ptr: u32,
         tz_len: u32,
         out_ptr: u32|
         -> i32 {
            let Some(tz_name) = read_string(&caller, tz_ptr, tz_len) else {
                return -1;
            };

            let Some(local) = wall_clock(unix_secs, &tz_name) else {
                return -1;
            };
            write_bytes(&mut caller, out_ptr, &local.to_wire())
        },
    )?;

    Ok(())
}

/// Copy a wire form into guest memory, answering `0` or `-1` for it.
fn write_bytes(caller: &mut Caller<'_, HostState>, out_ptr: u32, bytes: &[u8]) -> i32 {
    let Some(memory) = caller.get_export("memory").and_then(Extern::into_memory) else {
        return -1;
    };
    let data = memory.data_mut(caller);
    let start = out_ptr as usize;
    let Some(end) = start
        .checked_add(bytes.len())
        .filter(|it| *it <= data.len())
    else {
        return -1;
    };
    data[start..end].copy_from_slice(bytes);
    0
}

fn xml_lookup_text(
    xml_docs: &std::collections::HashMap<XmlId, XmlDocumentIndex>,
    doc_id: XmlId,
    path: &str,
) -> Option<String> {
    xml_docs.get(&doc_id)?.get_str(path).map(str::to_owned)
}

fn validate_kv_key(key: &str) -> Result<()> {
    if key.is_empty() || key.contains('/') || key.contains('\\') || key.contains("..") {
        bail!("invalid KV key");
    }
    Ok(())
}

fn kv_disk_path(base: &std::path::Path, key: &str) -> Result<std::path::PathBuf> {
    validate_kv_key(key)?;
    Ok(base.join(key))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::Path;

    use bmc_wasm_protocol::XmlId;
    use bmc_wasm_protocol::xml::XmlDocumentIndex;

    use tracing::Level;

    use super::{
        guest_log_level, json_kind_impl, json_len_impl, kv_disk_path, validate_kv_key,
        xml_lookup_text,
    };

    const XML_WIDGET_FEED: &[u8] = br#"
        <rss>
            <channel>
                <item>
                    <title>Launch</title>
                    <pubDate>Sat, 12 Apr 2026 18:00:00 GMT</pubDate>
                    <ttl>15</ttl>
                    <res duration="00:01:02" />
                </item>
            </channel>
        </rss>
    "#;

    #[test]
    fn each_guest_log_level_logs_at_its_own_level() {
        assert_eq!(
            [0, 1, 2, 3, 7].map(guest_log_level),
            [
                Level::DEBUG,
                Level::INFO,
                Level::WARN,
                Level::ERROR,
                Level::ERROR
            ]
        );
    }

    #[test]
    fn json_kind_tells_every_shape_apart_and_absence_from_all_of_them() {
        let doc = serde_json::json!({
            "resource": "formula-1/standings",
            "data": [],
            "flag": true,
            "count": 3,
            "nothing": null,
            "nested": { "entries": [1, 2] },
        });
        let kind = |path: &str| json_kind_impl(Some(&doc), path);

        assert_eq!(kind("/nothing"), 0);
        assert_eq!(kind("/flag"), 1);
        assert_eq!(kind("/count"), 2);
        assert_eq!(kind("/resource"), 3);
        assert_eq!(kind("/data"), 4, "an empty array is still an array");
        assert_eq!(kind("/nested"), 5);
        assert_eq!(kind("/absent"), -1);
        assert_eq!(
            json_kind_impl(None, "/data"),
            -1,
            "an unknown doc is absent"
        );
    }

    #[test]
    fn json_len_counts_containers_and_refuses_everything_else() {
        let doc = serde_json::json!({
            "empty": [],
            "rows": [1, 2, 3],
            "object": { "a": 1, "b": 2 },
            "scalar": "x",
        });
        let len = |path: &str| json_len_impl(Some(&doc), path);

        assert_eq!(len("/empty"), 0, "empty is a length, absence is not");
        assert_eq!(len("/rows"), 3);
        assert_eq!(len("/object"), 2);
        assert_eq!(len("/scalar"), -1);
        assert_eq!(len("/absent"), -1);
    }

    #[test]
    fn kv_key_validation_rejects_path_traversal_sequences() {
        assert!(validate_kv_key("../secret").is_err());
        assert!(validate_kv_key("subdir/key").is_err());
        assert!(validate_kv_key(r"subdir\key").is_err());
        assert!(validate_kv_key("").is_err());
        assert!(validate_kv_key("plain_key").is_ok());
    }

    #[test]
    fn kv_path_for_valid_key_stays_under_base_dir() {
        let base = Path::new("/tmp/widget-kv");
        let path = kv_disk_path(base, "pairing_guid").expect("BUG: valid key should resolve");

        assert_eq!(path, base.join("pairing_guid"));
    }

    #[test]
    fn xml_lookup_reads_multiple_fields_from_one_indexed_document() {
        let mut xml_docs = HashMap::new();
        let doc_id = XmlId::from_wire(1).expect("BUG: 1 is a valid wire ID");
        xml_docs.insert(
            doc_id,
            XmlDocumentIndex::parse(XML_WIDGET_FEED).expect("BUG: test XML should build an index"),
        );

        assert_eq!(
            xml_lookup_text(&xml_docs, doc_id, "//title"),
            Some("Launch".to_owned())
        );
        assert_eq!(
            xml_lookup_text(&xml_docs, doc_id, "//pubDate"),
            Some("Sat, 12 Apr 2026 18:00:00 GMT".to_owned())
        );
        assert_eq!(
            xml_lookup_text(&xml_docs, doc_id, "//res/@duration"),
            Some("00:01:02".to_owned())
        );
        assert_eq!(
            xml_lookup_text(&xml_docs, doc_id, "//title"),
            Some("Launch".to_owned())
        );

        xml_docs.remove(&doc_id);

        assert_eq!(xml_lookup_text(&xml_docs, doc_id, "//title"), None);
    }
}
