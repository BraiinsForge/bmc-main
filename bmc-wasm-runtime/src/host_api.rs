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

//! Host state and function bindings for WASM.
//!
//! Animation/transition draw-state (`PrevDrawValues`, `AnimationState`,
//! `TransitionState`, `ModalState`, `ScrollState`) lives in [`bmc_render`]
//! together with the renderer that owns it; this module imports those types.
//! See `bmc_render`'s crate-level docs for the rationale on `glam` being part
//! of the host-side public surface.

use chrono::{DateTime, FixedOffset};
#[cfg(feature = "audio")]
use std::cell::OnceCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs::File;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Read as _, Seek as _};
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use std::sync::mpsc;
use std::time::Duration;

use serde_json::Value;
use taffy::prelude::*;

use bmc_render::partition::StaticBytesKey;
use bmc_render::partition::static_layer::{
    AssetGeneration, FrameTree, MissPolicy, StaticLayerCache,
};
use bmc_render::partition::subtree::TreeHashes;
use bmc_render::renderer::Renderer;
use bmc_render::repaint::{FrameRepaint, LayeredFrame, LayeredTree, TargetContents, WalkOutcome};
use bmc_render::tree::{TreeResult, WalkState};

use bmc_ui::AudioId;
use bmc_wasm_protocol::{
    FetchOutcome, FetchRequestId, HttpListenerId, HttpRequestId, ImageJobId, JsonId, MdnsBrowseId,
    MdnsRegId, SocketId, SsdpSearchId, UdpBroadcastId, WebsocketId, WsHostClose, XmlId,
};
use bmc_widget_manifest::FileHash;

use crate::audio_registry::AudioRegistry;
use crate::image_decode_lock::ImageDecodePermit;
use crate::log_once::LoggedSites;
use crate::network::NetworkInfo;
use crate::runtime::{
    CredentialRefusal, CredentialView, DueTick, FetchAgent, FetchLogLimiter, ParamsSnapshot,
    TimerTable,
};
use crate::runtime_limits::RuntimeResourceLimits;
use crate::system::SystemSnapshot;
use bmc_wasm_protocol::versioned_snapshot::VersionedSnapshotCache;
use bmc_wasm_protocol::xml::XmlDocumentIndex;

pub(crate) fn namespaced_tag(instance_id: &str, tag: &str) -> String {
    format!("{instance_id}:{tag}")
}

/// Refused live-I/O attempts collected during a hermetic capture run.
#[derive(Default)]
pub struct HermeticRun {
    /// Each a `"<kind>: <target>"`, e.g. `"fetch: GET https://…"`.
    pub breaches: Vec<String>,
}

impl HermeticRun {
    /// Record a refused live-I/O attempt. `kind` is the egress class
    /// (`"fetch"`, `"websocket"`, …); `target` a human-readable destination.
    pub fn record(&mut self, kind: &str, target: &str) {
        self.breaches.push(format!("{kind}: {target}"));
    }
}

/// Every method in the IANA registry fits; the longest is `UPDATEREDIRECTREF`
/// (RFC 4437).
const MAX_FETCH_METHOD_BYTES: usize = 17;
/// Enough to read a configured endpoint back from a log line whole; a guest
/// can synthesise a longer one, and only its tail is lost.
const MAX_FETCH_URL_BYTES: usize = bmc_widget_manifest::MAX_PARAM_STRING_LENGTH;

/// Clip guest-supplied text to `max_bytes`, ending on a UTF-8 boundary.
pub(crate) fn bounded_guest_text(text: &str, max_bytes: usize) -> &str {
    let mut end = text.len().min(max_bytes);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    text.get(..end)
        .expect("BUG: bounded guest text ends on a UTF-8 boundary")
}

/// Which request a fetch belongs to, over the untruncated method and URL.
///
/// A digest rather than the text because this is what outlives the fetch:
/// held per failing request for the length of an outage,
/// where the guest URL it stands in for — whatever length the guest chose —
/// would be retained and never read.
/// Two requests colliding here share an episode,
/// costing the second one a suppressed log line —
/// bounded enough to prefer over the bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FetchRequestDigest(u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FetchRequestKey {
    method: String,
    guest_url: String,
    digest: FetchRequestDigest,
}

impl FetchRequestKey {
    /// A recorded fixture replays on the [`Self::joined`] form,
    /// and the interceptor it is matched to sees the URL the guest asked for,
    /// so a clip taken here would be a clip on identity.
    /// Clipping belongs to the rendered line instead:
    /// [`Self::shown_method`], [`Self::shown_url`].
    pub(crate) fn new(method: &str, guest_url: &str) -> Self {
        let mut hasher = DefaultHasher::new();
        method.hash(&mut hasher);
        guest_url.hash(&mut hasher);
        Self {
            method: method.to_owned(),
            guest_url: guest_url.to_owned(),
            digest: FetchRequestDigest(hasher.finish()),
        }
    }

    pub(crate) const fn digest(&self) -> FetchRequestDigest {
        self.digest
    }

    pub(crate) fn shown_method(&self) -> &str {
        bounded_guest_text(&self.method, MAX_FETCH_METHOD_BYTES)
    }

    pub(crate) fn shown_url(&self) -> &str {
        bounded_guest_text(&self.guest_url, MAX_FETCH_URL_BYTES)
    }

    pub(crate) fn joined(&self) -> String {
        format!("{} {}", self.method, self.guest_url)
    }
}

/// What a test reads back about the fetch logs the runtime admitted.
#[cfg(feature = "testing")]
#[derive(Default)]
pub(crate) struct FetchLogProbe {
    pub(crate) failure_log_count: usize,
    /// The refusal on the most recently *settled* fetch, in the form the log
    /// and the on-device egress check read it.
    ///
    /// Settled rather than logged, so that a test pinning suppression reads
    /// what the second attempt was and not what the first one left behind.
    pub(crate) last_refusal: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FetchCompletionContext {
    Normal,
    CredentialRefusal(CredentialRefusal),
    HermeticRefusal,
}

/// A response body the host keeps for the guest's callback.
#[derive(Debug)]
pub enum RetainedBody {
    Bytes(Vec<u8>),
    /// Opened when the widget asked, so a later delete or replace cannot change it.
    File {
        file: File,
        len: usize,
    },
}

impl RetainedBody {
    #[must_use]
    pub fn len(&self) -> usize {
        match self {
            Self::Bytes(bytes) => bytes.len(),
            Self::File { len, .. } => *len,
        }
    }

    /// The whole body. A file is read from offset 0, wherever its cursor stands.
    pub fn into_bytes(self) -> io::Result<Vec<u8>> {
        match self {
            Self::Bytes(bytes) => Ok(bytes),
            Self::File { mut file, len } => {
                file.rewind()?;
                let mut bytes = vec![0; len];
                file.read_exact(&mut bytes)?;
                Ok(bytes)
            }
        }
    }
}

/// A completed HTTP fetch response ready for delivery to WASM.
pub struct CompletedFetch {
    pub request_id: FetchRequestId,
    pub status: u32,
    /// The origin's own headers, lowercased.
    /// Empty for a host-decided outcome: no origin answered.
    pub headers: Vec<(String, String)>,
    pub body: RetainedBody,
    pub context: FetchCompletionContext,
}

/// `key` is absent for a stored-file open, which names no request to log or observe,
/// and for a settlement no `accept` preceded, which only the testing sender produces.
pub struct SettledFetch {
    pub key: Option<FetchRequestKey>,
    pub response: CompletedFetch,
}

/// Why a fetch slot is held.
pub enum InFlight {
    /// A request's key lives here and nowhere else:
    /// a settle thread holds the post-spend URL,
    /// so rebuilding it there would put a secret where only the placeholder form belongs.
    Request(FetchRequestKey),
    /// A stored-file open holds a slot like a fetch, but names no request.
    FileOpen,
}

/// The fetches a widget has outstanding, and the accounting that bounds them.
///
/// One rule holds that accounting together.
/// [`FetchState::accept`] records a request and hands back the channel that
/// settles it, and every answer travels that channel —
/// whether a transport thread produced it or the host wrote it directly,
/// as it does for a refusal.
/// A slot is released only in [`FetchState::drain_settled`],
/// so the set cannot drift from what the widget was told.
pub struct FetchState {
    /// Cloned into each background fetch thread,
    /// and used directly when the host settles a request itself.
    settle_tx: mpsc::Sender<CompletedFetch>,
    settle_rx: mpsc::Receiver<CompletedFetch>,
    /// Queued by `host_fetch_after`, still waiting for its firing time.
    delayed: Vec<DelayedFetch>,
    /// Accepted and not yet drained.
    in_flight: HashMap<FetchRequestId, InFlight>,
    /// In-flight requests the widget cancelled: their settlements are
    /// rewritten to [`FetchOutcome::Aborted`], never delivered as data.
    /// In-flight only, so the fetch limit bounds this set too.
    cancelled: HashSet<FetchRequestId>,
}

/// What [`FetchState::cancel`] found to act on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[must_use]
pub enum CancelDisposition {
    /// Removed from the queue before it ran: gone, slot freed, nothing owed.
    Stopped,
    /// Already away: its own reply settles as [`FetchOutcome::Aborted`].
    WillAbort,
    /// Neither queued nor awaiting settlement: nothing to act on.
    Unknown,
}

impl FetchState {
    fn new() -> Self {
        let (settle_tx, settle_rx) = mpsc::channel();
        Self {
            settle_tx,
            settle_rx,
            delayed: Vec::new(),
            in_flight: HashMap::new(),
            cancelled: HashSet::new(),
        }
    }

    /// Record a request the host has accepted, and hand back its settling
    /// channel. Dropping that channel without sending holds the slot until
    /// the runtime goes away.
    pub fn accept(
        &mut self,
        request_id: FetchRequestId,
        key: FetchRequestKey,
    ) -> mpsc::Sender<CompletedFetch> {
        self.in_flight.insert(request_id, InFlight::Request(key));
        self.settle_tx.clone()
    }

    /// Record a stored-file open, which settles through the same channel as a fetch.
    pub fn accept_file(&mut self, request_id: FetchRequestId) -> mpsc::Sender<CompletedFetch> {
        self.in_flight.insert(request_id, InFlight::FileOpen);
        self.settle_tx.clone()
    }

    /// Whether a request is queued or in flight.
    pub fn contains(&self, request_id: FetchRequestId) -> bool {
        self.in_flight.contains_key(&request_id)
            || self
                .delayed
                .iter()
                .any(|fetch| fetch.request_id == request_id)
    }

    /// Settlements delivered since the last drain, each releasing its slot.
    pub fn drain_settled(&mut self) -> Vec<SettledFetch> {
        let mut settled = Vec::new();
        while let Ok(mut response) = self.settle_rx.try_recv() {
            let key = match self.in_flight.remove(&response.request_id) {
                Some(InFlight::Request(key)) => Some(key),
                Some(InFlight::FileOpen) | None => None,
            };
            if self.cancelled.remove(&response.request_id) {
                response.status = FetchOutcome::Aborted.to_wire();
                response.headers.clear();
                response.body = RetainedBody::Bytes(Vec::new());
            }
            settled.push(SettledFetch { key, response });
        }
        settled
    }

    /// Cancel a request. Freeing a queued one's slot here, not at the drain,
    /// is what lets a caller cancel and re-send within one guest call.
    pub fn cancel(&mut self, request_id: FetchRequestId) -> CancelDisposition {
        let before = self.delayed.len();
        self.delayed.retain(|fetch| fetch.request_id != request_id);
        if self.delayed.len() != before {
            return CancelDisposition::Stopped;
        }
        if self.in_flight.contains_key(&request_id) {
            self.cancelled.insert(request_id);
            return CancelDisposition::WillAbort;
        }
        CancelDisposition::Unknown
    }

    pub fn queue_delayed(&mut self, fetch: DelayedFetch) {
        self.delayed.push(fetch);
    }

    /// The delayed queue: fire the requests whose time has come,
    /// or drop one the widget cancelled before it ran.
    pub fn delayed_mut(&mut self) -> &mut Vec<DelayedFetch> {
        &mut self.delayed
    }

    /// Whether anything is owed: a queued request, or one awaiting settlement.
    #[must_use]
    pub fn has_pending(&self) -> bool {
        !self.delayed.is_empty() || !self.in_flight.is_empty()
    }

    #[must_use]
    pub(crate) fn has_in_flight(&self) -> bool {
        !self.in_flight.is_empty()
    }

    /// Slots a widget is holding, against `max_fetches`.
    #[must_use]
    pub fn slots_used(&self) -> usize {
        self.delayed.len().saturating_add(self.in_flight.len())
    }

    /// A sender for a settlement no request is waiting on — teardown tests
    /// keep one alive to prove a dropped runtime hangs up on its threads.
    #[cfg(feature = "testing")]
    pub fn test_settle_sender(&self) -> mpsc::Sender<CompletedFetch> {
        self.settle_tx.clone()
    }
}

/// A decoded RGBA buffer that retains the device-wide permit through consumption.
#[derive(Debug)]
pub struct DecodedImage {
    rgba: Vec<u8>,
    width: u32,
    height: u32,
    permit: ImageDecodePermit,
}

impl DecodedImage {
    pub(crate) fn new(rgba: Vec<u8>, width: u32, height: u32, permit: ImageDecodePermit) -> Self {
        Self {
            rgba,
            width,
            height,
            permit,
        }
    }

    pub(crate) fn consume_with_rgba<R>(self, consume: impl FnOnce(&[u8], u32, u32) -> R) -> R {
        let result = consume(&self.rgba, self.width, self.height);
        drop(self.rgba);
        drop(self.permit);
        result
    }
}

impl<'a> From<&'a DecodedImage> for (&'a [u8], u32, u32) {
    fn from(value: &'a DecodedImage) -> Self {
        (&value.rgba, value.width, value.height)
    }
}

/// A completed off-thread image decode, ready for GPU upload and delivery.
#[derive(Debug)]
pub enum CacheWriteOutcome {
    Stored,
    Failed(String),
    Disabled,
    /// The widget asked for no cache entry.
    Unsaved,
}

pub struct CompletedImageDecode {
    pub job_id: ImageJobId,
    pub raw_tag: String,
    /// Registry tag (slot-namespaced) for the GPU texture upload.
    pub tag: String,
    pub result: Result<DecodedImage, String>,
    pub cache_write: CacheWriteOutcome,
    pub decode_us: u64,
}

impl CompletedFetch {
    /// A reply an interceptor supplied in place of the network,
    /// carrying whatever headers it stands in for.
    pub(crate) fn intercepted(
        request_id: FetchRequestId,
        reply: crate::runtime::InterceptedReply,
    ) -> Self {
        Self {
            request_id,
            status: reply.status,
            headers: reply.headers,
            body: RetainedBody::Bytes(reply.body),
            context: FetchCompletionContext::Normal,
        }
    }

    /// An outcome the host decided without hearing the origin out,
    /// so it carries no headers.
    pub(crate) fn host_decided(
        request_id: FetchRequestId,
        status: u32,
        body: Vec<u8>,
        context: FetchCompletionContext,
    ) -> Self {
        Self {
            request_id,
            status,
            headers: Vec::new(),
            body: RetainedBody::Bytes(body),
            context,
        }
    }

    #[cfg(feature = "testing")]
    pub fn test_sentinel() -> Self {
        Self {
            request_id: bmc_wasm_protocol::FetchRequestId::from_wire(1)
                .expect("BUG: 1 is non-zero so from_wire returns Some"),
            status: bmc_wasm_protocol::FetchOutcome::Network.to_wire(),
            headers: Vec::new(),
            body: RetainedBody::Bytes(Vec::new()),
            context: FetchCompletionContext::Normal,
        }
    }
}

/// A delayed fetch waiting for its fire time.
pub struct DelayedFetch {
    pub fire_at_ms: u64,
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
    pub timeout: Duration,
    pub request_id: FetchRequestId,
}

/// A timestamped event for fixture replay (SSDP, mDNS, WebSocket, etc.).
#[derive(Debug)]
pub struct FixtureEvent {
    /// Virtual time (monotonic ms) when this event should fire.
    pub at_ms: u64,
    /// The event payload.
    pub kind: FixtureEventKind,
}

/// Payload for a single fixture event.
#[derive(Debug, PartialEq)]
pub enum FixtureEventKind {
    SsdpFound {
        search_id: SsdpSearchId,
        data: String,
    },
    SsdpRemoved {
        search_id: SsdpSearchId,
        data: String,
    },
    MdnsFound {
        browse_id: MdnsBrowseId,
        data: String,
    },
    MdnsRemoved {
        browse_id: MdnsBrowseId,
        data: String,
    },
    WsOpen {
        ws_id: WebsocketId,
    },
    WsMessage {
        ws_id: WebsocketId,
        data: Vec<u8>,
    },
    WsClose {
        ws_id: WebsocketId,
        code: u16,
    },
    WsHostClosed {
        ws_id: WebsocketId,
        reason: WsHostClose,
    },
    SocketConnected {
        socket_id: SocketId,
    },
    SocketData {
        socket_id: SocketId,
        data: Vec<u8>,
    },
    SocketClosed {
        socket_id: SocketId,
        code: u32,
    },
    UdpResponse {
        broadcast_id: UdpBroadcastId,
        data: String,
        source: String,
    },
    AudioPlay {
        sound_id: AudioId,
        volume: u32,
        name: String,
        duration_ms: u32,
    },
    LedSetEndless {
        effect: u8,
        r: u8,
        g: u8,
        b: u8,
        period_ms: u32,
        scope: u8,
    },
    LedSetTemporary {
        effect: u8,
        r: u8,
        g: u8,
        b: u8,
        period_ms: u32,
        duration_ms: u32,
        scope: u8,
    },
    LedStop,
}

/// Phase of the guest lifecycle the runtime is currently executing.
///
/// Set immediately before each guest-call site in `WasmWidgetRuntime` and reset to [`Self::Idle`]
/// when the call returns. Read by guarded host imports to decide whether the call is allowed
/// in the current phase (the matrix lives in `runtime/imports/guards.rs`).
///
/// Single-threaded guest + host-serialised calls = at most one non-`Idle` value at any time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Lifecycle {
    /// Outside any guest call. Most imports are dormant; assets registered here would have no
    /// frame to bind to and trap (pre-existing behaviour).
    Idle,
    /// `init` is on the stack. Setup work — assets, KV reads, request_frame, etc.
    Init,
    /// `render` is on the stack. `host_submit_tree`, touch readbacks, and frame requests are
    /// all legal here.
    Render,
    /// `on_params_update` is on the stack. State mutation + `request_frame` are legal;
    /// submitting a tree is not (the next render is the rendering opportunity).
    ParamsUpdate,
    /// `on_system_update` is on the stack. Same import surface as [`Self::ParamsUpdate`],
    /// but a separate phase so traps and logs name the right hook.
    SystemUpdate,
    /// `on_credentials_update` is on the stack.
    /// Shares [`Self::ParamsUpdate`]'s import surface,
    /// and is separate for the same reason.
    CredentialsUpdate,
    /// `on_touch` is on the stack. Fired once per Wayland drain that delivered
    /// touch activity. `request_frame` is legal (and is how the widget asks to
    /// re-render in response); submitting a tree and touch readback are not —
    /// the queued touch is consumed at the next render, not here.
    Touch,
    /// `on_network_update` is on the stack — the Deck's SSID or IP changed.
    /// Shares [`Self::Touch`]'s import surface:
    /// the widget re-reads `host_network_info` and decides via `request_frame`
    /// whether to repaint.
    NetworkUpdate,
    /// `on_sleep` is on the stack — release off-scene resources.
    Sleep,
    /// `on_wake` is on the stack — rebuild guest state; `request_frame` is legal.
    Wake,
    /// `unload` is on the stack. Synchronous cleanup only; frame requests no-op.
    Unload,
    /// A test export is on the stack.
    /// Render-only imports refuse it as they refuse every phase but `render`.
    #[cfg(any(test, feature = "hermetic-host"))]
    Test,
}

/// The namespace a widget's host-side assets live under.
///
/// Read-only outside [`HostState`], which renames the static layer's owner with it.
#[derive(Debug)]
pub(crate) struct InstanceId(String);

impl InstanceId {
    #[must_use]
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl std::fmt::Display for InstanceId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Fallback id when no compositor token is supplied (testbed/capture harness).
fn synthetic_instance_id() -> String {
    static NEXT: AtomicU32 = AtomicU32::new(1);
    format!("dev-{}", NEXT.fetch_add(1, Ordering::Relaxed))
}

/// A registered audio sample with metadata.
#[derive(Debug)]
pub struct AudioSample {
    /// Raw encoded audio data (WAV/OGG/MP3).
    pub data: Arc<[u8]>,
    /// Human-readable name (from widget registration).
    pub name: String,
    /// Duration in milliseconds (computed at registration by decoding).
    pub duration_ms: u32,
}

/// State for event fixture replay — holds sorted events and stub channel senders.
#[derive(Debug)]
pub struct FixtureEventState {
    /// Events sorted by `at_ms` (ascending).
    pub events: Vec<FixtureEvent>,
    /// Next event index to replay.
    pub cursor: usize,
    /// Senders for injecting WebSocket events into stub connections.
    pub ws_event_txs: HashMap<WebsocketId, mpsc::Sender<WsEvent>>,
    /// Senders for injecting socket events into stub connections.
    pub socket_event_txs: HashMap<SocketId, mpsc::Sender<SocketEvent>>,
    /// Senders for injecting mDNS events into stub browse sessions.
    pub mdns_event_txs: HashMap<MdnsBrowseId, mpsc::Sender<MdnsEvent>>,
    /// Senders for injecting SSDP events into stub search sessions.
    pub ssdp_event_txs: HashMap<SsdpSearchId, mpsc::Sender<SsdpEvent>>,
    /// Senders for injecting UDP broadcast events into stub sessions.
    pub udp_event_txs: HashMap<UdpBroadcastId, mpsc::Sender<UdpBroadcastEvent>>,
}

/// A WebSocket event queued for delivery to WASM.
#[derive(Debug)]
pub enum WsEvent {
    /// Connection successfully opened.
    Open,
    /// A message was received. A binary one that is not UTF-8 arrives empty.
    Message(String),
    /// The peer closed the connection with this code, or it failed.
    Close(u16),
    /// The host closed the connection, or never opened it.
    HostClosed(WsHostClose),
}

/// An active WebSocket connection managed by a background thread.
pub struct ActiveWebSocket {
    /// Channel to send outbound messages to the background write loop.
    pub msg_tx: mpsc::Sender<WsOutbound>,
    /// Channel to receive inbound events from the background read loop.
    pub event_rx: mpsc::Receiver<WsEvent>,
    pub destination: WsDestination,
    /// Credential slots the connect or any message spent.
    pub spent_slots: BTreeSet<String>,
    /// Set when the host closed the socket on the widget's behalf, or refused to open it.
    /// The widget receives this in place of whatever the thread reports.
    pub host_close: Option<WsHostClose>,
}

/// Where a WebSocket's messages go.
/// A message has no URL of its own, so the egress pin judges it by this.
#[derive(Debug, PartialEq, Eq)]
pub enum WsDestination {
    /// Nothing was dialled: a fixture or hermetic stub, whose messages go nowhere.
    Stub,
    /// The host and effective port the connection was dialled to.
    Dialled { host: String, port: u16 },
    /// The pin cannot judge this destination, so no credential may follow it.
    Unpinnable,
}

/// Close code the peer gets for a message refused because of the credential it spends.
pub const WS_CLOSE_POLICY_VIOLATION: u16 = 1008;

/// Close code the peer gets for a socket whose spent credential's account changed.
pub const WS_CLOSE_SERVICE_RESTART: u16 = 1012;

/// Outbound message or control signal for a WebSocket background thread.
pub enum WsOutbound {
    /// Send a text message.
    Text(String),
    /// Close the connection, sending the peer this code when one is given.
    Close(Option<u16>),
}

/// A TLS socket event queued for delivery to WASM.
#[derive(Debug)]
pub enum SocketEvent {
    /// Connection successfully established.
    Connected,
    /// Data received from the remote end.
    Data(Vec<u8>),
    /// Connection closed (0 = normal, non-zero = error).
    Closed(u32),
}

/// An active TLS socket connection managed by a background thread.
pub struct ActiveSocket {
    /// Channel to send outbound data to the background write loop.
    pub write_tx: mpsc::Sender<SocketOutbound>,
    /// Channel to receive inbound events from the background read loop.
    pub event_rx: mpsc::Receiver<SocketEvent>,
}

/// Outbound data or control signal for a socket background thread.
pub enum SocketOutbound {
    /// Write data bytes.
    Data(Vec<u8>),
    /// Close the connection.
    Close,
}

/// An mDNS event queued for delivery to WASM.
#[derive(Debug, Clone)]
pub enum MdnsEvent {
    /// Service found/resolved — carries JSON with service details.
    Found(String),
    /// Service removed — carries the service full name.
    Removed(String),
}

/// An active mDNS browse session managed by a background thread.
pub struct ActiveMdnsBrowse {
    /// Channel to receive mDNS events from the background thread.
    pub event_rx: mpsc::Receiver<MdnsEvent>,
    /// Signal the background thread to stop.
    pub stop_tx: mpsc::Sender<()>,
}

/// An SSDP event queued for delivery to WASM.
#[derive(Debug)]
pub enum SsdpEvent {
    /// Device found — carries JSON with device details.
    Found(String),
    /// Device removed — carries the USN string (from SSDP NOTIFY byebye).
    Removed(String),
}

/// An active SSDP search session managed by a background thread.
pub struct ActiveSsdpSearch {
    /// Channel to receive SSDP events from the background thread.
    pub event_rx: mpsc::Receiver<SsdpEvent>,
    /// Signal the background thread to stop.
    pub stop_tx: mpsc::Sender<()>,
}

/// A UDP broadcast event queued for delivery to WASM.
#[derive(Debug)]
pub enum UdpBroadcastEvent {
    /// Response received — carries (response_data, source_address).
    Response(String, String),
}

/// An active UDP broadcast session managed by a background thread.
pub struct ActiveUdpBroadcast {
    /// Channel to receive events from the background thread.
    pub event_rx: mpsc::Receiver<UdpBroadcastEvent>,
    /// Signal the background thread to stop.
    pub stop_tx: mpsc::Sender<()>,
}

/// A decoded mDNS Found event accumulated for testing inspection.
#[cfg(feature = "testing")]
#[derive(Debug)]
pub struct CapturedMdnsEvent {
    pub fullname: String,
}

/// An active mDNS service registration.
pub struct ActiveMdnsRegistration {
    /// The daemon owning this registration.
    pub daemon: mdns_sd::ServiceDaemon,
    /// Full service name (for unregistration).
    pub fullname: String,
}

/// An inbound HTTP request queued for delivery to WASM.
///
/// The `request_id` is assigned host-side at delivery time (so it can come
/// from a single shared counter), not in the listener thread.
pub struct HttpInboundRequest {
    pub method: String,
    pub path: String,
    pub headers: String,
    pub body: Vec<u8>,
    /// Channel for the background thread to receive the WASM response.
    pub response_tx: mpsc::Sender<HttpListenerResponse>,
}

/// Response data sent from WASM back to the HTTP listener background thread.
pub struct HttpListenerResponse {
    pub status: u16,
    pub headers: String,
    pub body: Vec<u8>,
}

/// An active HTTP listener managed by a background thread.
pub struct ActiveHttpListener {
    /// Receiver for inbound requests from the background thread.
    pub request_rx: mpsc::Receiver<HttpInboundRequest>,
    /// Signal to stop the listener.
    pub stop_tx: mpsc::Sender<()>,
    /// Actual bound port (useful when port=0 for ephemeral).
    pub port: u16,
}

pub use bmc_render::FrameTimings;

/// Frame-scheduler state.
///
/// Tracks the three independent inputs that decide what the host does next:
///
/// * [`Self::widget_delay_ms`] — what the widget asked for via
///   `request_frame()` (= `Some(0)`) or `request_frame_after(N)`.
/// * [`Self::has_active_animations`] — whether the last submitted tree still
///   has running animations or transitions.
/// * [`Self::interaction_pending`] — whether clicks/drags were delivered this
///   frame and the widget has not yet had a chance to render its reaction.
/// * [`Self::deferred_wasm_render_at_ms`] — the deadline of an outstanding
///   `request_frame_after`, which outlives the animation frames rendered
///   before it.
///
/// Whether to render at all ([`Self::wants_next_frame`]), how long to wait
/// ([`Self::effective_delay_ms`]) and whether the next frame can skip WASM
/// ([`Self::is_animation_only_frame`]) are all *derived* on query rather
/// than stored, so no writer can clobber a clamp another set earlier in the
/// same frame.
pub(crate) struct FrameScheduleState {
    /// Widget's requested delay before the next render. `Some(0)` ≡
    /// `request_frame()`; `Some(n)` ≡ `request_frame_after(n)`; `None` means
    /// no widget request this frame.
    pub widget_delay_ms: Option<u32>,

    /// Whether the last submitted tree still has active host-side animations
    /// or transitions that require further frames.
    pub has_active_animations: bool,

    /// Whether clicks/drags were delivered this frame. Forces the next frame
    /// to be an immediate full-WASM render so the widget can react — even if
    /// the widget then asked for a longer `request_frame_after` after
    /// consuming the interaction.
    pub interaction_pending: bool,

    /// Boundary-cadence wake for host-rendered time nodes; uncapped by animations.
    pub host_frame_delay_ms: Option<u32>,

    /// Frame poll cadence (ms) capping the effective wake while animations
    /// are active. Set from `RuntimeConfig::animation_frame_delay_ms`.
    pub animation_frame_delay_ms: u32,

    /// Monotonic deadline (ms) for the next forced full WASM render requested
    /// by `request_frame_after`. Kept separate from [`Self::widget_delay_ms`],
    /// which a cached frame clears, so the deadline survives the animation
    /// frames rendered before it.
    ///
    /// Uses monotonic_ms instead of counting down by `delta_ms` because
    /// sub-millisecond frames truncate to 0 and stall countdown timers.
    pub deferred_wasm_render_at_ms: Option<u64>,

    /// Monotonic ms at the last full WASM render. Used to compute the
    /// real elapsed delta for WASM (not just the animation frame's ~16ms).
    pub last_wasm_render_at_ms: u64,
}

impl FrameScheduleState {
    fn new() -> Self {
        Self {
            widget_delay_ms: None,
            has_active_animations: false,
            interaction_pending: false,
            host_frame_delay_ms: None,
            animation_frame_delay_ms: bmc_render::animation::DEFAULT_ANIMATION_FRAME_DELAY_MS,
            deferred_wasm_render_at_ms: None,
            last_wasm_render_at_ms: 0,
        }
    }

    /// Reset per-frame inputs before a new host render pass begins.
    pub fn begin_render_frame(&mut self) {
        self.widget_delay_ms = None;
        self.has_active_animations = false;
        self.interaction_pending = false;
        self.host_frame_delay_ms = None;
    }

    /// Request a full-WASM render after `delay_ms` (monotonic `now`).
    ///
    /// Soonest-wins, with each field guarded on its own terms:
    /// [`Self::widget_delay_ms`] lives for one frame, while
    /// [`Self::deferred_wasm_render_at_ms`] outlives it by design. Guarding the
    /// persistent deadline with the per-frame delay holds only within a frame —
    /// once [`Self::begin_render_frame`] has cleared the delay, a later and
    /// longer request would push the deadline out and lose the render owed.
    pub fn request_frame_after(&mut self, delay_ms: u32, now: u64) {
        self.widget_delay_ms = Some(
            self.widget_delay_ms
                .map_or(delay_ms, |pending| pending.min(delay_ms)),
        );
        let at = now + u64::from(delay_ms);
        self.deferred_wasm_render_at_ms = Some(
            self.deferred_wasm_render_at_ms
                .map_or(at, |pending| pending.min(at)),
        );
    }

    /// Whether anything wants the host to render a next frame, as of monotonic
    /// `now`.
    ///
    /// [`Self::deferred_wasm_render_at_ms`] counts, and must: an animation-only
    /// frame clears [`Self::widget_delay_ms`] with no guest run to re-request
    /// it, so once those animations settle the widget's own deadline is all
    /// that is left wanting a frame.
    pub fn wants_next_frame(&self, now: u64) -> bool {
        self.widget_delay_ms.is_some()
            || self.has_active_animations
            || self.interaction_pending
            || self.host_frame_delay_ms.is_some()
            || self.deferred_delay_ms(now).is_some()
    }

    /// Remaining wait until the deferred full-WASM deadline, if one is pending.
    fn deferred_delay_ms(&self, now: u64) -> Option<u32> {
        let deadline = self.deferred_wasm_render_at_ms?;
        Some(u32::try_from(deadline.saturating_sub(now)).unwrap_or(u32::MAX))
    }

    /// Whether the next frame can replay the cached tree without running WASM.
    ///
    /// Only an *immediate* widget request (`request_frame()` ≡ `Some(0)`) blocks
    /// the cached path. A deferred one asked to run again in `n` ms, not on
    /// every frame in between, and [`Self::deferred_wasm_render_at_ms`] already
    /// forces the guest run once that deadline elapses.
    pub fn is_animation_only_frame(&self) -> bool {
        (self.has_active_animations || self.host_frame_delay_ms.is_some())
            && !self.interaction_pending
            && self.widget_delay_ms.is_none_or(|delay_ms| delay_ms > 0)
    }

    /// Effective delay before the host should wake for the next render —
    /// the min of all active constraints, as of monotonic `now`.
    pub fn effective_delay_ms(&self, now: u64) -> Option<u32> {
        if self.interaction_pending {
            return Some(0);
        }
        let cap = self
            .has_active_animations
            .then_some(self.animation_frame_delay_ms);
        [
            self.widget_delay_ms,
            cap,
            self.host_frame_delay_ms,
            self.deferred_delay_ms(now),
        ]
        .into_iter()
        .flatten()
        .min()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RendererAssetGate {
    Active,
    Dormant,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum RendererDeliveryActivity {
    #[default]
    Idle,
    GpuAccessed,
}

#[derive(Clone, Copy)]
struct RendererGpuAccess {
    context: NonNull<()>,
    invoke: unsafe fn(NonNull<()>) -> anyhow::Result<()>,
}

#[derive(Default)]
pub(crate) struct StagedGuestDeliveries {
    pub fetch_responses: Vec<SettledFetch>,
    pub image_decodes: Vec<CompletedImageDecode>,
    pub websocket_events: Vec<(WebsocketId, WsEvent)>,
    pub socket_events: Vec<(SocketId, SocketEvent)>,
    pub mdns_events: Vec<(MdnsBrowseId, MdnsEvent)>,
    pub ssdp_events: Vec<(SsdpSearchId, SsdpEvent)>,
    pub udp_events: Vec<(UdpBroadcastId, UdpBroadcastEvent)>,
    pub http_requests: Vec<(HttpListenerId, HttpInboundRequest)>,
    /// Each due timer with the number of periods its tick covers.
    pub timer_ticks: Vec<DueTick>,
    renderer_activity: RendererDeliveryActivity,
}

impl StagedGuestDeliveries {
    pub fn is_empty(&self) -> bool {
        self.fetch_responses.is_empty()
            && self.image_decodes.is_empty()
            && self.websocket_events.is_empty()
            && self.socket_events.is_empty()
            && self.mdns_events.is_empty()
            && self.ssdp_events.is_empty()
            && self.udp_events.is_empty()
            && self.http_requests.is_empty()
            && self.timer_ticks.is_empty()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GuestTree {
    Pending,
    Committed,
}

/// A deserialized guest tree kept for replay, with the size it was laid out at.
pub(crate) struct CachedTree {
    pub node: bmc_render::tree::Node,
    pub width: f32,
    pub height: f32,
    /// The static key and node hashes of the tree's wire bytes,
    /// which a replay keys its layer by and records its nodes from.
    /// Without them, a replay that captures the layer anew
    /// leaves the next guest frame nothing to patch.
    pub hashes: TreeHashes,
}

#[cfg(test)]
impl CachedTree {
    /// `node` laid out at `width`×`height`, keyed as its wire bytes would be.
    pub fn keyed(node: bmc_render::tree::Node, width: f32, height: f32) -> Self {
        let hashes = bmc_render::partition::subtree::host_tree_key(&node)
            .expect("BUG: test trees fit the wire format");
        Self {
            node,
            width,
            height,
            hashes,
        }
    }
}

/// What a render drew besides a single tree.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FrameExtras {
    /// Each walk counts as a buffer painted, so a second one in a render
    /// would settle a repaint the other buffer is still owed.
    pub trees_walked: usize,
    pub drew_outside_tree: bool,
}

impl FrameExtras {
    /// Whether no buffer but the one this render painted holds what it drew.
    pub fn owe_every_buffer(self) -> bool {
        self.trees_walked > 1 || self.drew_outside_tree
    }
}

/// What a hook without a renderer asked to evict.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum DeferredEviction {
    /// Every renderer asset of the widget.
    All,
    /// The renderer assets under a guest tag prefix.
    Prefix(String),
}

/// Host-side state accessible to WASM via host functions.
#[cfg_attr(
    all(test, feature = "testing"),
    expect(
        clippy::struct_excessive_bools,
        reason = "the testing feature's unload flag and the test-only walk failure hook \
                  make four flags"
    )
)]
pub(crate) struct HostState {
    /// Renderer parked by `WasmWidgetRuntime::with_renderer` for the duration of a
    /// render scope. `None` outside a render scope; a host import that needs the renderer then
    /// traps the guest with `wasmi::Error::new("renderer accessed outside render scope")`
    /// rather than panic the host.
    pub renderer_ptr: Option<NonNull<dyn Renderer>>,
    /// Renderer evictions left for the next render scope,
    /// because no renderer was parked or GPU access was refused.
    pub(crate) deferred_evictions: BTreeSet<DeferredEviction>,

    renderer_gpu_access: Option<RendererGpuAccess>,
    renderer_gpu_access_failure: Option<String>,

    renderer_asset_gate: RendererAssetGate,

    pub walk: WalkState,

    /// Scheduler state for full WASM reruns and cached-tree animation wakes.
    pub frame_schedule: FrameScheduleState,

    /// One-shot clicks on buttons and interactive canvases (on finger-up)
    pub tree_clicks: HashMap<String, bmc_render::tree::TouchHit>,

    /// Active drag positions on interactive canvases (while finger is down)
    pub tree_drags: HashMap<String, bmc_render::tree::TouchHit>,

    /// Delta time since last frame (for animations)
    pub delta_ms: u32,

    /// How the last frame repainted its target.
    pub last_repaint: FrameRepaint,

    /// What the last frame did with its static layer; `None` when it walked no tree.
    pub last_layer: Option<WalkOutcome>,

    /// What the running render drew besides one tree,
    /// which the damage history cannot describe.
    pub frame_extras: FrameExtras,

    /// The boxes the last walk laid out, while a host outlines them;
    /// `None` while it does not, so a walk collects nothing.
    /// Shared, so a report taken every tick only counts a reference.
    pub layout_outlines: Option<Arc<[bmc_render::tree::LayoutOutline]>>,

    /// The widget's static layer in the renderer, under its instance id,
    /// and the damage history of the export buffers it paints into.
    pub layered: LayeredTree,

    /// The last committed tree, which animation-only frames replay.
    pub cached_tree: Option<CachedTree>,

    /// Whether the running guest render has committed a tree.
    ///
    /// The guest can still run out of fuel after `host_submit_tree` returns,
    /// with its tree already painted on the target.
    /// Replaying it would paint the tree over itself,
    /// blending translucent draws and advancing animations twice.
    pub guest_tree: GuestTree,

    /// Current wall-clock time, set by the host before each render().
    /// Used by `host_get_system_time()` — the runtime never calls `Local::now()`.
    pub system_time: chrono::DateTime<chrono::FixedOffset>,

    /// Monotonic clock in ms, set by the host before each render().
    /// Used for deferred timer checks and wasm_delta computation.
    pub monotonic_ms: u64,

    /// Per-instance widget parameters, materialised from the wayland `deck_widget.params`
    /// event (compositor) or applied directly from the manifest defaults (testbed).
    ///
    /// Order is alphabetical-by-key (the inner `BTreeMap` inside [`ParamsSnapshot`]) so the
    /// on-wire serialisation is deterministic and snapshot byte-equality is meaningful.
    ///
    /// The wrapping [`VersionedSnapshotCache`] is the encapsulation:
    /// it folds the source-of-truth value, the change marker the SDK reads
    /// via `host_params_version`, and the lazily-encoded bytes `host_params_snapshot`
    /// writes to guest memory into one unit. `replace()` is the only mutation path
    /// — version-bump and cache-invalidation invariants live inside the cache,
    /// so the field is `pub` here without compromising them.
    pub params: bmc_wasm_protocol::versioned_snapshot::VersionedSnapshotCache<ParamsSnapshot>,

    /// Guest-lifecycle phase the runtime is currently in. See [`Lifecycle`].
    /// Single-threaded guest, so this is a plain field — only one phase can be active at a time.
    pub current_lifecycle: Lifecycle,

    /// Next fetch request ID counter (for `FetchRequestId::alloc`).
    pub next_request_id: u32,

    pub fetches: FetchState,

    /// Requests whose response bodies stay host-owned during guest delivery.
    pub fetch_body_refs: HashSet<FetchRequestId>,

    /// Bodies exposed only while their retained fetch callback is running.
    pub active_fetch_bodies: HashMap<FetchRequestId, RetainedBody>,

    /// Receiver for completed off-thread image decodes.
    pub image_decode_rx: mpsc::Receiver<CompletedImageDecode>,

    /// Sender cloned into each background image-decode thread.
    pub image_decode_tx: mpsc::Sender<CompletedImageDecode>,

    pub staged_guest_deliveries: StagedGuestDeliveries,

    /// Next image-decode job id counter (for `ImageJobId::alloc`).
    pub next_image_job_id: u32,

    /// Number of image decodes currently in flight.
    pub in_flight_image_decodes: u32,

    pub(crate) image_decode_lock_path: Option<std::path::PathBuf>,

    /// Parsed JSON documents, keyed by doc_id.
    pub json_docs: HashMap<JsonId, Value>,

    /// Next JSON document ID counter (for `JsonId::alloc`).
    pub next_json_id: u32,

    /// Owned XML lookup indices built once at `host_xml_parse` time.
    pub xml_indices: HashMap<XmlId, XmlDocumentIndex>,

    /// Next XML document ID counter (for `XmlId::alloc`).
    pub next_xml_id: u32,

    /// Active WebSocket connections, keyed by ws_id.
    pub websockets: HashMap<WebsocketId, ActiveWebSocket>,

    /// The protocol the widget was built for, `None` until its `__bmc_sdk_init` answers,
    /// which is after the module's `start` function runs.
    /// Each gate decides what an unknown version means for it.
    pub widget_protocol_version: Option<(u16, u16, u16)>,

    /// Next WebSocket ID counter (for `WebsocketId::alloc`).
    pub next_ws_id: u32,

    /// Active TLS socket connections, keyed by socket_id.
    pub sockets: HashMap<SocketId, ActiveSocket>,

    /// Next socket ID counter (for `SocketId::alloc`).
    pub next_socket_id: u32,

    /// Active mDNS browse sessions, keyed by browse_id.
    pub mdns_browses: HashMap<MdnsBrowseId, ActiveMdnsBrowse>,

    /// Next mDNS browse ID counter (for `MdnsBrowseId::alloc`).
    pub next_mdns_browse_id: u32,

    /// Active mDNS service registrations, keyed by reg_id.
    pub mdns_registrations: HashMap<MdnsRegId, ActiveMdnsRegistration>,

    /// Next mDNS registration ID counter (for `MdnsRegId::alloc`).
    pub next_mdns_reg_id: u32,

    /// Active SSDP search sessions, keyed by search_id.
    pub ssdp_searches: HashMap<SsdpSearchId, ActiveSsdpSearch>,

    /// Next SSDP search ID counter (for `SsdpSearchId::alloc`).
    pub next_ssdp_search_id: u32,

    /// Active UDP broadcast sessions, keyed by broadcast_id.
    pub udp_broadcasts: HashMap<UdpBroadcastId, ActiveUdpBroadcast>,

    /// Next UDP broadcast ID counter (for `UdpBroadcastId::alloc`).
    pub next_udp_broadcast_id: u32,

    /// Per-widget key-value storage directory (None = persistence disabled).
    pub kv_store_path: Option<PathBuf>,

    /// In-memory cache of KV data (lazy-loaded from disk on first access).
    pub kv_cache: HashMap<String, Vec<u8>>,

    /// Active HTTP listeners, keyed by listener_id.
    pub http_listeners: HashMap<HttpListenerId, ActiveHttpListener>,

    /// Next HTTP listener ID counter (for `HttpListenerId::alloc`).
    pub next_http_listener_id: u32,

    pub(crate) timers: TimerTable,

    /// Per-request response senders: request_id → sender for the response.
    pub http_response_txs: HashMap<HttpRequestId, mpsc::Sender<HttpListenerResponse>>,

    /// Next HTTP request ID counter (for `HttpRequestId::alloc`). Shared
    /// across all HTTP listeners so two concurrent listeners never emit the
    /// same `HttpRequestId` and overwrite each other in `http_response_txs`.
    pub next_http_request_id: u32,

    /// Optional host-provided interceptor for fetch requests.
    /// Called with `(method, url)` before hitting the network.
    /// Return `Some((status, body))` to short-circuit, `None` to proceed normally.
    pub fetch_interceptor: Option<crate::runtime::FetchInterceptor>,

    /// Base-URL rewrites `(from_prefix, to_prefix)`; the first matching
    /// prefix maps the URL at the last hop, ahead of secret substitution
    /// and the egress check — dev plumbing that points a widget's
    /// hard-coded API base at a simulator. Set via `RuntimeConfig`.
    pub url_rewrites: Vec<(String, String)>,

    /// Hermetic-run state; `None` is a normal run. Set via `RuntimeConfig`.
    pub hermetic: Option<HermeticRun>,

    /// Called when a fetch response is delivered. Use for recording/logging.
    pub fetch_observer: Option<crate::runtime::FetchObserver>,

    #[cfg(any(test, feature = "hermetic-host"))]
    pub(crate) guest_log_sink: Option<crate::runtime::GuestLogSink>,
    #[cfg(any(test, feature = "hermetic-host"))]
    pub(crate) guest_panic: Option<crate::runtime::GuestPanic>,

    pub(crate) fetch_log_limiter: FetchLogLimiter,

    pub(crate) logged_sites: LoggedSites,

    /// Headers of the response being delivered right now, held only for its
    /// `__on_fetch_response` call — the one window a widget can read them in.
    pub(crate) delivering_fetch_headers: Option<(FetchRequestId, Vec<(String, String)>)>,

    #[cfg(feature = "testing")]
    pub(crate) fetch_log_probe: FetchLogProbe,

    /// Agent supplied by `RuntimeConfig`, then cloned into background fetch
    /// threads. Its pool scope is chosen by the runtime's owner.
    pub fetch_agent: FetchAgent,

    /// Whether to record network events for fixture generation.
    pub record_events: bool,

    /// Event fixture replay state (SSDP, mDNS, WebSocket, etc.).
    /// When present, host functions create stub channels instead of real connections.
    pub event_fixtures: Option<FixtureEventState>,

    /// Buffer for recording live events when `record_events` is enabled.
    /// Populated by `deliver_*` methods; drained via `take_recorded_events()`.
    pub recorded_events: Vec<FixtureEvent>,

    /// Deck-wide system state delivered to widgets — operator-controlled settings
    /// (timezone, time/date/number/temperature/unit formats, week start) and the
    /// resolved next-alarm entry. The runtime's `host_format_*` imports read
    /// the relevant fields directly out of `system.snapshot().settings` so a
    /// settings change is observable to widgets without any extra plumbing.
    pub system: VersionedSnapshotCache<SystemSnapshot>,

    /// The Deck's own SSID + IP, read on demand by the `host_network_info` getter.
    /// Unversioned: the embedder stores the new value first, then fires
    /// `on_network_update`, which re-reads it through the getter.
    pub network_info: NetworkInfo,

    /// The host's own formatter, for the text the host words rather than the widget.
    /// The process-wide one for the device language the embedder hands in,
    /// so a widget costs a pointer and a frame takes no lock; widgets do not see it.
    pub(crate) host_intl: std::sync::Arc<bmc_intl::Intl>,

    /// Third channel of the same shape as `params` and `system`.
    pub credentials: VersionedSnapshotCache<CredentialView>,

    /// The secret values behind those slots.
    ///
    /// Deliberately a bare field — no version, no cache, no encoder,
    /// because no import may hand these to the guest.
    /// The runtime spends them itself when substituting
    /// into an outbound request.
    pub credential_secrets: bmc_widget_protocol::CredentialSecrets,

    /// The stored files the params name, by id; no import hands them to the guest.
    pub files: HashMap<FileHash, PathBuf>,

    /// Per-frame timing breakdown from the last rendered frame.
    pub last_timings: FrameTimings,

    /// Fuel charged per profiling section in the current frame; drained per frame.
    /// `BTreeMap` keeps the report's section order deterministic.
    pub profile_sections: BTreeMap<String, u64>,

    /// Per-runtime caps for host-side resources.
    pub resource_limits: RuntimeResourceLimits,
    /// xorshift64 PRNG state. `None` means "not yet seeded" — the next
    /// `host_random_u32` call lazy-seeds from `monotonic_ms`. `Some(s)` is
    /// the live xorshift state, including any deterministic seed forwarded
    /// from `RuntimeConfig::rng_seed`.
    pub rng_state: Option<u64>,

    pub(crate) shut_down: bool,
    #[cfg(feature = "testing")]
    pub(crate) unload_ran: bool,
    #[cfg(feature = "testing")]
    pub(crate) delivered_events: u64,
    #[cfg(feature = "testing")]
    pub mdns_captured_events: Vec<CapturedMdnsEvent>,

    /// Sender for widget-perspective LED requests. `None` when LED control
    /// is unavailable.
    pub led_request_sender: Option<mpsc::Sender<crate::led_request::LedRequest>>,

    /// Per-guest allocator for non-zero LED request ids.
    pub led_request_alloc: crate::led_request::LedRequestIdAllocator,

    /// Registered audio samples + tag dedup + active playback sinks.
    /// The host stores original encoded data and decodes on each play.
    pub audio: AudioRegistry,

    /// Namespaces every host-side asset tag — the compositor-minted instance
    /// token, or a synthetic `dev-N` for the testbed/capture harness.
    pub(crate) instance_id: InstanceId,

    /// Per-instance asset cache, curried to this widget's bucket.
    pub asset_cache: Option<crate::disk_cache::DiskCache>,

    /// Per-widget immutable source for package-backed assets.
    pub package_assets: Option<crate::PackageAssetStore>,

    pub(crate) renderer_assets: crate::renderer_assets::RendererAssetLedger,

    pub(crate) renderer_asset_failure: Option<String>,

    /// Fails the next replay's walk, as no real tree makes taffy fail.
    #[cfg(test)]
    pub(crate) fail_next_walk: bool,

    pub(crate) last_asset_restoration: Option<crate::runtime::RendererAssetRestorationObservation>,

    /// Audio output stream — must stay alive for the entire session.
    /// Opened by the first sound played, as most instances never play one.
    /// Holds `None` if audio output is unavailable (headless, no ALSA, etc.).
    #[cfg(feature = "audio")]
    audio_stream: OnceCell<Option<(rodio::OutputStream, rodio::OutputStreamHandle)>>,

    /// Logical viewport dimensions the widget renders into.
    /// Set by `WasmWidgetRuntime::new` before the guest's
    /// `init` runs and never mutated thereafter.
    ///
    /// Read via the `host_widget_size` import
    /// (SDK `widget_size()` free function).
    pub widget_width: u32,
    pub widget_height: u32,
    pub viewport_shape: bmc_ui::ViewportShape,
    pub display_width: u32,
    pub display_height: u32,
    pub display_shape: bmc_ui::DisplayShape,
    pub display_dpi: u32,
}

impl HostState {
    /// Hand a guest's `host_log` line to the log sink, or to `tracing` without one.
    #[cfg_attr(
        not(any(test, feature = "hermetic-host")),
        expect(clippy::unused_self, reason = "only a test host has a log sink")
    )]
    pub(crate) fn log_guest_line(&mut self, level: tracing::Level, msg: &str) {
        #[cfg(any(test, feature = "hermetic-host"))]
        if let Some(sink) = self.guest_log_sink.as_mut() {
            sink(level, msg);
            return;
        }
        match level {
            tracing::Level::DEBUG => tracing::debug!("{msg}"),
            tracing::Level::INFO => tracing::info!("{msg}"),
            tracing::Level::WARN => tracing::warn!("{msg}"),
            _ => tracing::error!("{msg}"),
        }
    }

    pub(crate) fn renderer_asset_registration_matches(
        &self,
        raw_tag: &str,
        kind: crate::renderer_assets::RendererAssetKind,
        backing: &crate::renderer_assets::AssetBacking,
    ) -> bool {
        let Some(existing) = self.renderer_assets.get(raw_tag) else {
            return true;
        };
        if existing.kind == kind && existing.backing.can_transition_to(backing) {
            return true;
        }
        tracing::warn!(
            instance_id = %self.instance_id,
            tag = %raw_tag,
            requested_kind = ?kind,
            requested_backing = ?backing,
            recorded_kind = ?existing.kind,
            recorded_backing = ?existing.backing,
            "renderer asset registration rejected: tag already has an incompatible registration"
        );
        false
    }

    pub(crate) fn record_renderer_asset(
        &mut self,
        raw_tag: String,
        kind: crate::renderer_assets::RendererAssetKind,
        id: crate::renderer_assets::RendererAssetId,
        backing: crate::renderer_assets::AssetBacking,
    ) -> bool {
        self.renderer_assets
            .record(
                raw_tag,
                crate::renderer_assets::RendererAssetRecord {
                    kind,
                    id,
                    demand_restoration: if backing.is_restorable() {
                        crate::renderer_assets::DemandRestoration::Pending
                    } else {
                        crate::renderer_assets::DemandRestoration::Unavailable
                    },
                    backing,
                },
            )
            .is_ok()
    }

    pub(crate) fn mark_renderer_assets_dormant(&mut self) {
        self.renderer_asset_gate = RendererAssetGate::Dormant;
    }

    pub(crate) fn mark_renderer_assets_active(&mut self) {
        self.renderer_asset_gate = RendererAssetGate::Active;
    }

    pub(crate) fn renderer_assets_are_dormant(&self) -> bool {
        self.renderer_asset_gate != RendererAssetGate::Active
    }

    pub(crate) fn begin_renderer_delivery(&mut self) {
        self.staged_guest_deliveries.renderer_activity = RendererDeliveryActivity::Idle;
        self.renderer_gpu_access_failure = None;
    }

    pub(crate) fn install_renderer_gpu_access<F>(&mut self, callback: &mut F)
    where
        F: FnMut() -> anyhow::Result<()>,
    {
        unsafe fn invoke<F>(context: NonNull<()>) -> anyhow::Result<()>
        where
            F: FnMut() -> anyhow::Result<()>,
        {
            // SAFETY: installation derives this pointer from a live `&mut F`;
            // delivery clears it before that borrow ends.
            let callback = unsafe { context.cast::<F>().as_mut() };
            callback()
        }

        self.renderer_gpu_access = Some(RendererGpuAccess {
            context: NonNull::from(callback).cast(),
            invoke: invoke::<F>,
        });
    }

    pub(crate) fn clear_renderer_gpu_access(&mut self) {
        self.renderer_gpu_access = None;
    }

    #[cfg(test)]
    pub(crate) fn renderer_gpu_access_is_installed(&self) -> bool {
        self.renderer_gpu_access.is_some()
    }

    pub(crate) fn require_renderer_gpu_access(&mut self) -> anyhow::Result<()> {
        let Some(access) = self.renderer_gpu_access else {
            bmc_render::gpu_access::authorize_gpu_access();
            return Ok(());
        };
        // SAFETY: `install_renderer_gpu_access` stores the matching trampoline
        // and the callback remains live until delivery clears the entry.
        if let Err(error) = unsafe { (access.invoke)(access.context) } {
            self.renderer_gpu_access_failure = Some(error.to_string());
            return Err(error);
        }
        bmc_render::gpu_access::authorize_gpu_access();
        self.staged_guest_deliveries.renderer_activity = RendererDeliveryActivity::GpuAccessed;
        Ok(())
    }

    pub(crate) fn take_renderer_gpu_access_failure(&mut self) -> Option<String> {
        self.renderer_gpu_access_failure.take()
    }

    pub(crate) fn renderer_was_accessed_during_delivery(&self) -> bool {
        self.staged_guest_deliveries.renderer_activity == RendererDeliveryActivity::GpuAccessed
    }

    /// In a hermetic run, record a breach and return `true`; else `false`.
    /// Call sites: `if state.refuse_live_io(kind, target) { return reject; }`.
    pub(crate) fn refuse_live_io(&mut self, kind: &str, target: &str) -> bool {
        self.hermetic
            .as_mut()
            .map(|run| run.record(kind, target))
            .is_some()
    }

    /// Close every WebSocket that spent a slot whose account `incoming` changes.
    ///
    /// A service such as Home Assistant keeps a socket authenticated
    /// after the one message that spent the token,
    /// so a rotated or removed account would stay in use until the next reconnect.
    pub(crate) fn close_websockets_on_account_change(
        &mut self,
        incoming: &bmc_widget_protocol::CredentialSecrets,
    ) {
        for (ws_id, ws) in &mut self.websockets {
            if ws.host_close.is_some() {
                continue;
            }
            let Some(slot) = ws
                .spent_slots
                .iter()
                .find(|slot| self.credential_secrets.slot_differs(incoming, slot))
            else {
                continue;
            };
            tracing::info!(
                ws_id = ws_id.to_wire(),
                slot,
                "closing WebSocket: the account it spent has changed"
            );
            ws.host_close = Some(WsHostClose::AccountChanged);
            let _ = ws
                .msg_tx
                .send(WsOutbound::Close(Some(WS_CLOSE_SERVICE_RESTART)));
        }
    }

    /// Whether the widget reads the host's closes of a WebSocket as events of their own;
    /// not before its version is known.
    #[must_use]
    pub fn reads_ws_host_close(&self) -> bool {
        self.widget_protocol_version
            .is_some_and(|version| version >= bmc_wasm_protocol::WS_HOST_CLOSE_PROTOCOL)
    }

    /// Whether the widget takes a WebSocket message as text the host checked;
    /// not before its version is known.
    #[must_use]
    pub fn reads_checked_ws_text(&self) -> bool {
        self.widget_protocol_version
            .is_some_and(|version| version >= bmc_wasm_protocol::WS_CHECKED_TEXT_PROTOCOL)
    }

    /// Create new host state with default `system` / `params` snapshots
    /// (version 0). The runtime constructor stages the operator-supplied
    /// initial snapshots via `.replace(...)` to bump both to version 1
    /// before `init()` runs.
    #[expect(
        clippy::too_many_lines,
        reason = "constructor initializes every independent host service and runtime registry"
    )]
    pub fn new(
        resource_limits: RuntimeResourceLimits,
        system_time: DateTime<FixedOffset>,
        fetch_agent: FetchAgent,
    ) -> Self {
        let (image_decode_tx, image_decode_rx) = mpsc::channel();
        let instance_id = synthetic_instance_id();
        Self {
            layered: LayeredTree::new(widget_static_layer(&instance_id)),
            renderer_ptr: None,
            deferred_evictions: BTreeSet::new(),
            renderer_gpu_access: None,
            renderer_gpu_access_failure: None,
            renderer_asset_gate: RendererAssetGate::Active,
            renderer_assets: crate::renderer_assets::RendererAssetLedger::default(),
            renderer_asset_failure: None,
            #[cfg(test)]
            fail_next_walk: false,
            last_asset_restoration: None,
            walk: WalkState {
                taffy: TaffyTree::with_capacity(64),
                ..WalkState::default()
            },
            frame_schedule: FrameScheduleState::new(),
            tree_clicks: HashMap::new(),
            tree_drags: HashMap::new(),
            delta_ms: 0,
            last_repaint: FrameRepaint::NoTree,
            last_layer: None,
            frame_extras: FrameExtras::default(),
            layout_outlines: None,
            cached_tree: None,
            guest_tree: GuestTree::Pending,
            system_time,
            monotonic_ms: 0,
            params: VersionedSnapshotCache::new(ParamsSnapshot::new(BTreeMap::new())),
            current_lifecycle: Lifecycle::Idle,
            next_request_id: 1,
            fetches: FetchState::new(),
            fetch_body_refs: HashSet::new(),
            active_fetch_bodies: HashMap::new(),
            files: HashMap::new(),
            image_decode_rx,
            image_decode_tx,
            staged_guest_deliveries: StagedGuestDeliveries::default(),
            next_image_job_id: 1,
            in_flight_image_decodes: 0,
            image_decode_lock_path: None,
            json_docs: HashMap::new(),
            next_json_id: 1,
            xml_indices: HashMap::new(),
            next_xml_id: 1,
            websockets: HashMap::new(),
            widget_protocol_version: None,
            next_ws_id: 1,
            sockets: HashMap::new(),
            next_socket_id: 1,
            mdns_browses: HashMap::new(),
            next_mdns_browse_id: 1,
            mdns_registrations: HashMap::new(),
            next_mdns_reg_id: 1,
            ssdp_searches: HashMap::new(),
            next_ssdp_search_id: 1,
            udp_broadcasts: HashMap::new(),
            next_udp_broadcast_id: 1,
            kv_store_path: None,
            kv_cache: HashMap::new(),
            http_listeners: HashMap::new(),
            next_http_listener_id: 1,
            timers: TimerTable::new(
                resource_limits.max_timers,
                resource_limits.min_timer_period_ms,
            ),
            http_response_txs: HashMap::new(),
            next_http_request_id: 1,
            fetch_interceptor: None,
            url_rewrites: Vec::new(),
            hermetic: None,
            fetch_observer: None,
            #[cfg(any(test, feature = "hermetic-host"))]
            guest_log_sink: None,
            #[cfg(any(test, feature = "hermetic-host"))]
            guest_panic: None,
            fetch_log_limiter: FetchLogLimiter::default(),
            logged_sites: LoggedSites::default(),
            delivering_fetch_headers: None,
            #[cfg(feature = "testing")]
            fetch_log_probe: FetchLogProbe::default(),
            fetch_agent,
            record_events: false,
            event_fixtures: None,
            recorded_events: Vec::new(),
            system: VersionedSnapshotCache::new(SystemSnapshot::default()),
            network_info: NetworkInfo::default(),
            host_intl: bmc_intl::shared_formatter(bmc_intl::Language::default()),
            credentials: VersionedSnapshotCache::new(CredentialView::default()),
            credential_secrets: bmc_widget_protocol::CredentialSecrets::default(),
            last_timings: FrameTimings::default(),
            profile_sections: BTreeMap::new(),
            resource_limits,
            rng_state: None, // None = auto-seed on first use (from monotonic_ms)
            shut_down: false,
            #[cfg(feature = "testing")]
            unload_ran: false,
            #[cfg(feature = "testing")]
            delivered_events: 0,
            #[cfg(feature = "testing")]
            mdns_captured_events: Vec::new(),
            led_request_sender: None,
            led_request_alloc: crate::led_request::LedRequestIdAllocator::new(),
            audio: AudioRegistry::new(),
            instance_id: InstanceId(instance_id),
            asset_cache: None,
            package_assets: None,
            #[cfg(feature = "audio")]
            audio_stream: OnceCell::new(),
            widget_width: 0,
            widget_height: 0,
            viewport_shape: bmc_ui::ViewportShape::Rectangular,
            display_width: 0,
            display_height: 0,
            display_shape: bmc_ui::DisplayShape::Rectangular,
            display_dpi: 0,
        }
    }

    /// The audio output, opened on first use.
    #[cfg(feature = "audio")]
    pub(crate) fn audio_output(&self) -> Option<&rodio::OutputStreamHandle> {
        let stream = self
            .audio_stream
            .get_or_init(|| match rodio::OutputStream::try_default() {
                Ok(stream) => Some(stream),
                Err(e) => {
                    tracing::warn!("audio output unavailable: {e} — audio_play will be a no-op");
                    None
                }
            });
        stream.as_ref().map(|(_, handle)| handle)
    }

    /// Reset per-frame flags.
    pub fn begin_render_frame(&mut self) {
        self.frame_schedule.begin_render_frame();
    }

    #[must_use]
    pub fn fetch_slots_used(&self) -> usize {
        self.fetches.slots_used()
    }

    /// Accumulate `us` wall-clock micros into the named profile section. The
    /// `_us` name marks the unit apart from the guest fuel sections.
    pub fn add_profile_us(&mut self, name: &str, us: u64) {
        *self.profile_sections.entry(name.to_owned()).or_default() += us;
    }

    /// Evict every host-side audio asset (sample + matching playback sinks)
    /// whose tag starts with `prefix`. Returns the number of evicted entries.
    ///
    /// Renderer-side eviction is the caller's responsibility.
    pub fn evict_audio_prefix(&mut self, prefix: &str) -> usize {
        self.audio.evict_prefix(prefix)
    }

    /// Wrap a guest-supplied tag with this instance's id prefix.
    /// Every host-side asset registration and eviction goes through this
    /// helper, so two `WasmWidgetRuntime`s for the same widget can use the
    /// same slot names without collision.
    #[must_use]
    pub fn namespaced_tag(&self, tag: &str) -> String {
        namespaced_tag(self.instance_id.as_str(), tag)
    }

    /// The bare namespace root (`instance_id`) every asset tag lives under.
    /// `evict_prefix(instance_namespace())` sweeps the whole bucket.
    #[must_use]
    pub fn instance_namespace(&self) -> &str {
        self.instance_id.as_str()
    }

    /// Evict every host-side audio asset belonging to this widget instance.
    /// Returns the number of evicted entries.
    /// Used as the audio-side safety sweep in `WasmWidgetRuntime`'s `Drop`;
    /// renderer-side assets are reclaimed when the caller drops their
    /// caller-owned `FemtoVgRenderer`.
    pub fn evict_widget(&mut self) -> usize {
        let prefix = self.instance_id.as_str().to_owned();
        self.evict_audio_prefix(&prefix)
    }

    pub(crate) fn shutdown_workers(&mut self) {
        if self.shut_down {
            return;
        }
        self.shut_down = true;

        for browse in self.mdns_browses.values() {
            let _ = browse.stop_tx.send(());
        }
        for search in self.ssdp_searches.values() {
            let _ = search.stop_tx.send(());
        }
        for broadcast in self.udp_broadcasts.values() {
            let _ = broadcast.stop_tx.send(());
        }
        for listener in self.http_listeners.values() {
            let _ = listener.stop_tx.send(());
        }

        self.mdns_browses.clear();
        self.ssdp_searches.clear();
        self.udp_broadcasts.clear();
        self.http_listeners.clear();
        self.websockets.clear();
        self.sockets.clear();
        self.http_response_txs.clear();
        self.mdns_registrations.clear();
    }
}

impl HostState {
    /// Whether the next frame replays the cached tree instead of running the
    /// guest.
    ///
    /// Answered here so the render path and the host's pre-frame
    /// "does this preserve the target?" question cannot disagree: predicting a
    /// replay and then running the guest preserves pixels the guest may not
    /// repaint, and the previous tree shows through the gaps of the new one.
    pub(crate) fn will_replay_cached_tree(&self) -> bool {
        self.frame_schedule.is_animation_only_frame()
            && !self.walk.interaction.has_pending_events()
            && self.cached_tree.is_some()
            && !self.deferred_wasm_render_due()
    }

    /// Whether a `request_frame_after` deadline has come up, which forces the
    /// guest to run.
    ///
    /// Reads `monotonic_ms` rather than counting `delta_ms` down, which
    /// sub-millisecond frames truncate to 0 and stall.
    pub(crate) fn deferred_wasm_render_due(&self) -> bool {
        self.frame_schedule
            .deferred_wasm_render_at_ms
            .is_some_and(|deadline_ms| self.monotonic_ms >= deadline_ms)
    }

    /// Keep the boxes a walk laid out, while a host outlines them.
    pub(crate) fn keep_outlines(&mut self, outlines: Vec<bmc_render::tree::LayoutOutline>) {
        if let Some(kept) = &mut self.layout_outlines {
            *kept = outlines.into();
        }
    }

    /// What the static layer cache needs to know about `tree_node`, a tree of this widget
    /// whose wire bytes key as `static_bytes`.
    ///
    /// Keyed before rendering: a static half matching the previous frame's leaves the layer valid,
    /// so the frame blits instead of re-rasterising content that did not change.
    pub(crate) fn layer_frame(
        &self,
        tree_node: &bmc_render::tree::Node,
        static_bytes: StaticBytesKey,
        fresh: bool,
        now_unix_secs: i64,
    ) -> FrameTree {
        FrameTree {
            patchable: true,
            ..self.walk.layer_frame(
                tree_node,
                Some(static_bytes),
                (self.widget_width, self.widget_height),
                AssetGeneration::Ledger(self.renderer_assets.generation()),
                fresh,
                now_unix_secs,
                &self.host_intl,
            )
        }
    }

    /// Ready the target for a draw outside the tree, which no damage history describes,
    /// clearing it if the host kept it and nothing in this render has drawn over it yet.
    pub(crate) fn draw_outside_tree(&mut self, renderer: &mut dyn Renderer) {
        self.frame_extras.drew_outside_tree = true;
        if self.layered.take_target() == TargetContents::Preserved {
            renderer.clear_frame();
        }
    }

    /// Account for the walk of `frame`, which `result` describes:
    /// commit the layer, keep the nodes it was drawn from, and note how the frame repainted.
    pub(crate) fn finish_walk(
        &mut self,
        renderer: &mut dyn Renderer,
        frame: &LayeredFrame,
        result: &mut TreeResult,
    ) {
        let walked_assets = AssetGeneration::Ledger(self.renderer_assets.generation());
        self.frame_extras.trees_walked += 1;
        self.last_layer = Some(WalkOutcome::of(result));
        self.last_repaint = self
            .layered
            .finish_walk(renderer, frame, result, walked_assets);
    }

    /// Name the widget `instance_id`, which also owns its static layer.
    pub(crate) fn set_instance_id(&mut self, instance_id: String) {
        assert!(
            !self.layered.static_layer().may_hold_layer(),
            "BUG: renaming a widget after a capture orphans its layer in the renderer"
        );
        self.layered = LayeredTree::new(widget_static_layer(&instance_id));
        self.instance_id = InstanceId(instance_id);
    }
}

/// A widget's static layer cache, owned by its asset namespace.
///
/// A widget's tree is rebuilt only when its state changes,
/// so after a miss it captures again at the next one.
fn widget_static_layer(instance_id: &str) -> StaticLayerCache {
    StaticLayerCache::new(
        bmc_render::renderer::LayerOwner::Widget(instance_id.to_owned()),
        MissPolicy::NextTree,
    )
}

#[cfg(test)]
mod tests {
    use std::fs::OpenOptions;

    use super::{
        CancelDisposition, CompletedFetch, DecodedImage, DelayedFetch, FetchCompletionContext,
        FetchRequestKey, FetchState, FrameScheduleState, HermeticRun, HostState,
        MAX_FETCH_URL_BYTES, RendererAssetGate, RetainedBody,
    };
    use bmc_render::interaction::Rect;
    use bmc_render::repaint::DamageHistory;
    use bmc_wasm_protocol::{FetchOutcome, FetchRequestId};

    use crate::image_decode_lock::ImageDecodePermit;
    use crate::runtime::FetchAgent;
    use crate::runtime_limits::RuntimeResourceLimits;

    #[test]
    fn decoded_image_holds_permit_while_rgba_is_consumed() {
        let dir = tempfile::tempdir().expect("BUG: tempdir should be available");
        let path = dir.path().join("image-decode.lock");
        let decoded = DecodedImage::new(
            vec![0; 4],
            1,
            1,
            ImageDecodePermit::acquire(Some(&path))
                .expect("BUG: image decode permit should be available"),
        );
        let contender = OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("BUG: contender should open the image decode lock");

        let rgba_len = decoded.consume_with_rgba(|rgba, width, height| {
            assert_eq!((width, height), (1, 1));
            let error = rustix::fs::flock(
                &contender,
                rustix::fs::FlockOperation::NonBlockingLockExclusive,
            )
            .expect_err("next decode must wait while GPU upload consumes RGBA");
            assert_eq!(error, rustix::io::Errno::WOULDBLOCK);
            rgba.len()
        });
        assert_eq!(rgba_len, 4);

        rustix::fs::flock(
            &contender,
            rustix::fs::FlockOperation::NonBlockingLockExclusive,
        )
        .expect("image decode permit should release after RGBA consumption");
    }

    /// A guest chooses what it asks for,
    /// and the outcome line is a `warn!` that survives into production,
    /// so what it shows has to be bounded.
    ///
    /// The bounds asserted are the log's own, not the constants the clip is
    /// taken against: read from those, this stays green with the clip widened
    /// to `usize::MAX`.
    #[test]
    fn a_log_line_bounds_the_guest_text_it_shows() {
        /// Far past the longest registered method, and past any endpoint
        /// worth reading back — a line rather than a page is all this claims.
        const READABLE_METHOD_BYTES: usize = 32;
        const READABLE_URL_BYTES: usize = 4_096;

        let key = FetchRequestKey::new(&"M".repeat(1_000), &"https://long.test/".repeat(1_000));

        assert!(
            key.shown_method().len() <= READABLE_METHOD_BYTES,
            "a method field {} bytes wide is not a method",
            key.shown_method().len(),
        );
        assert!(
            key.shown_url().len() <= READABLE_URL_BYTES,
            "a url field {} bytes wide is a flood, not a log line",
            key.shown_url().len(),
        );
    }

    /// Clipped here, a URL past the cap would record short,
    /// miss the fixture on replay, and leave the hermetic runtime
    /// refusing a fetch the recording had captured.
    #[test]
    fn the_joined_form_carries_the_request_whole() {
        let url = format!("https://long.test/{}", "p".repeat(MAX_FETCH_URL_BYTES));

        let key = FetchRequestKey::new("GET", &url);

        assert_eq!(key.joined(), format!("GET {url}"));
    }

    /// Clipping decides what is *shown*, never who is who: were identity
    /// clipped too, the second endpoint's first failure would be read as a
    /// repeat of the first's and never logged.
    #[test]
    fn two_urls_alike_past_the_cap_are_still_separate_requests() {
        let shared = format!("https://example.test/{}", "p".repeat(MAX_FETCH_URL_BYTES));

        let one = FetchRequestKey::new("GET", &format!("{shared}one"));
        let other = FetchRequestKey::new("GET", &format!("{shared}other"));

        assert_eq!(
            one.shown_url(),
            other.shown_url(),
            "the shown text is clipped to the same prefix",
        );
        assert_ne!(
            one.digest(),
            other.digest(),
            "the digest is the whole of a request's identity, so sharing one \
             would merge two endpoints and swallow the second's first failure",
        );
    }

    #[test]
    fn a_key_clips_a_multibyte_url_below_the_cap_rather_than_splitting_a_char() {
        let straddling = format!("h{}", "é".repeat(MAX_FETCH_URL_BYTES));

        let key = FetchRequestKey::new("GET", &straddling);

        assert_eq!(
            key.shown_url().len(),
            MAX_FETCH_URL_BYTES - 1,
            "a two-byte char straddling the cap must be dropped whole",
        );
        assert!(straddling.starts_with(key.shown_url()));
    }

    /// A cancel names one request, and an id naming none can never settle.
    /// Remembering it would grow `cancelled` for as long as the widget runs,
    /// unnoticed by the fetch limit, which counts slots rather than cancels.
    #[test]
    fn cancelling_an_unknown_id_is_refused_and_remembers_nothing() {
        // Ids start at 1; zero is the wire's "no request".
        let mut counter = 1;
        let mut fetches = FetchState::new();
        let real = FetchRequestId::alloc(&mut counter);
        let _settle = fetches.accept(real, FetchRequestKey::new("GET", "https://example.test/"));

        let unknown = FetchRequestId::alloc(&mut counter);
        assert_eq!(
            fetches.cancel(unknown),
            CancelDisposition::Unknown,
            "an id naming no request reports nothing to act on"
        );
        assert!(
            fetches.cancelled.is_empty(),
            "and leaves nothing behind to remember it by"
        );
        assert_eq!(fetches.slots_used(), 1, "nor does it take a fetch slot");

        assert_eq!(
            fetches.cancel(real),
            CancelDisposition::WillAbort,
            "an in-flight request cannot be stopped, only rewritten"
        );
        assert_eq!(
            fetches.cancelled.len(),
            1,
            "and it is remembered, since its own reply is still coming"
        );
    }

    /// The slot must free within the very call — a cancelling caller
    /// re-sends before the host can drain.
    #[test]
    fn cancelling_a_queued_fetch_frees_its_slot_and_owes_nothing() {
        let mut counter = 1;
        let mut fetches = FetchState::new();
        let queued = FetchRequestId::alloc(&mut counter);
        fetches.queue_delayed(DelayedFetch {
            fire_at_ms: 1_000,
            method: "GET".to_owned(),
            url: "https://example.test/delayed".to_owned(),
            headers: Vec::new(),
            body: None,
            timeout: std::time::Duration::from_secs(10),
            request_id: queued,
        });
        assert_eq!(fetches.slots_used(), 1, "a queued request reserves a slot");

        assert_eq!(fetches.cancel(queued), CancelDisposition::Stopped);
        assert_eq!(fetches.slots_used(), 0, "the reservation frees immediately");
        assert!(
            fetches.cancelled.is_empty(),
            "nothing will settle, so nothing is owed or remembered"
        );
        assert!(
            fetches.drain_settled().is_empty(),
            "and no settlement was manufactured for it"
        );
    }

    /// The cancel rewrite must leave nothing of the origin's answer:
    /// a body or a content type on an abort would read as delivered data.
    #[test]
    fn a_settlement_returns_its_key_and_a_cancelled_one_is_stripped_bare() {
        let mut counter = 1;
        let mut fetches = FetchState::new();
        let kept = FetchRequestId::alloc(&mut counter);
        let cancelled = FetchRequestId::alloc(&mut counter);
        let key = FetchRequestKey::new("GET", "https://example.test/kept");
        let settles = [
            (fetches.accept(kept, key.clone()), kept),
            (
                fetches.accept(
                    cancelled,
                    FetchRequestKey::new("GET", "https://example.test/gone"),
                ),
                cancelled,
            ),
        ];
        assert_eq!(fetches.cancel(cancelled), CancelDisposition::WillAbort);

        for (settle, request_id) in settles {
            settle
                .send(CompletedFetch {
                    request_id,
                    status: FetchOutcome::Http(200).to_wire(),
                    headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                    body: RetainedBody::Bytes(b"{}".to_vec()),
                    context: FetchCompletionContext::Normal,
                })
                .expect("BUG: the drain receiver lives in `fetches`");
        }

        let settled = fetches.drain_settled();
        let by_id = |id| {
            settled
                .iter()
                .find(|s| s.response.request_id == id)
                .expect("BUG: both settlements were sent above")
        };
        assert_eq!(
            by_id(kept).key.as_ref().map(FetchRequestKey::joined),
            Some(key.joined()),
            "a settlement comes back with the key its acceptance recorded"
        );
        let aborted = by_id(cancelled);
        assert_eq!(
            FetchOutcome::from_wire(aborted.response.status),
            Some(FetchOutcome::Aborted)
        );
        assert!(matches!(&aborted.response.body, RetainedBody::Bytes(body) if body.is_empty()));
        assert!(
            aborted.response.headers.is_empty(),
            "an abort must not carry the origin's headers"
        );
    }

    /// The joint between a replayed fixture and what a widget can read:
    /// a fixture's headers have to survive into the delivered response,
    /// or replay judges a body the live path would have refused.
    #[test]
    fn an_intercepted_reply_carries_its_headers_into_delivery() {
        let request_id = FetchRequestId::from_wire(1).expect("BUG: 1 is a valid id");
        let delivered = CompletedFetch::intercepted(
            request_id,
            crate::runtime::InterceptedReply {
                status: FetchOutcome::Http(200).to_wire(),
                headers: vec![("content-type".to_owned(), "application/json".to_owned())],
                body: b"{}".to_vec(),
            },
        );

        assert_eq!(
            delivered.headers,
            vec![("content-type".to_owned(), "application/json".to_owned())]
        );
        assert_eq!(delivered.context, FetchCompletionContext::Normal);
    }

    /// A fresh widget state whose cache has handed `layers` a capture of a static tree.
    fn planned_capture() -> (
        HostState,
        bmc_render::renderer::test_support::ShapingRecorder,
        bmc_render::partition::static_layer::LayerPlan,
    ) {
        use bmc_render::partition::static_layer::{AssetGeneration, FrameTree, LayerKey};
        use bmc_render::partition::{LayoutKey, StaticHash};

        let mut state = HostState::new(
            RuntimeResourceLimits::default(),
            chrono::Local::now().fixed_offset(),
            FetchAgent::default(),
        );
        let mut layers = bmc_render::renderer::test_support::ShapingRecorder::new(100.0, 20.0)
            .with_static_layers();
        let tree = FrameTree {
            key: Some(LayerKey {
                size: (100, 20),
                static_hash: StaticHash(1),
                layout: LayoutKey(0),
                assets: AssetGeneration::Unchanging,
            }),
            has_static_content: true,
            scrolling: false,
            fresh: true,
            patchable: false,
        };
        let plan = state.layered.static_layer_mut().plan(&mut layers, tree);
        (state, layers, plan)
    }

    #[test]
    #[should_panic(expected = "orphans its layer")]
    fn renaming_a_widget_after_a_capture_is_a_bug() {
        use bmc_render::partition::static_layer::AssetGeneration;
        use bmc_render::renderer::prelude::*;
        use bmc_render::tree::StaticLayer;

        let (mut state, mut layers, plan) = planned_capture();
        assert!(layers.begin_static_layer(state.layered.static_layer().owner(), 100, 20));
        state.layered.static_layer_mut().commit(
            &mut layers,
            plan,
            StaticLayer::Captured { empty: false },
            None,
            AssetGeneration::Unchanging,
        );
        state.set_instance_id("renamed".to_owned());
    }

    #[test]
    #[should_panic(expected = "orphans its layer")]
    fn renaming_a_widget_after_a_failed_walk_is_a_bug() {
        let (mut state, _layers, _) = planned_capture();
        // The walk began the capture and failed before its commit.
        state.layered.fail();
        state.set_instance_id("renamed".to_owned());
    }

    #[test]
    fn renderer_asset_gate_tracks_committed_renderability() {
        let mut state = HostState::new(
            RuntimeResourceLimits::default(),
            chrono::Local::now().fixed_offset(),
            FetchAgent::default(),
        );

        state.mark_renderer_assets_dormant();
        assert!(state.renderer_assets_are_dormant());
        assert_eq!(state.renderer_asset_gate, RendererAssetGate::Dormant);

        state.mark_renderer_assets_active();
        assert!(!state.renderer_assets_are_dormant());
        assert_eq!(state.renderer_asset_gate, RendererAssetGate::Active);
    }

    #[test]
    fn a_widget_whose_version_is_not_known_yet_gets_the_old_websocket_contract() {
        let mut state = HostState::new(
            RuntimeResourceLimits::default(),
            chrono::Local::now().fixed_offset(),
            FetchAgent::default(),
        );

        assert!(!state.reads_ws_host_close());
        assert!(!state.reads_checked_ws_text());

        state.widget_protocol_version = Some(bmc_wasm_protocol::PROTOCOL_VERSION);
        assert!(state.reads_ws_host_close());
        assert!(state.reads_checked_ws_text());
    }

    #[cfg(feature = "audio")]
    #[test]
    fn an_instance_that_plays_nothing_never_opens_the_audio_output() {
        let state = HostState::new(
            RuntimeResourceLimits::default(),
            chrono::Local::now().fixed_offset(),
            FetchAgent::default(),
        );

        assert!(
            state.audio_stream.get().is_none(),
            "opening the output can block for good on a host routing ALSA to PipeWire"
        );
    }

    #[test]
    fn delayed_fetch_is_pending_but_not_in_flight() {
        let mut counter = 1;
        let mut fetches = FetchState::new();
        let queued = FetchRequestId::alloc(&mut counter);
        fetches.queue_delayed(DelayedFetch {
            fire_at_ms: 1_000,
            method: "GET".to_owned(),
            url: "https://example.test/delayed".to_owned(),
            headers: Vec::new(),
            body: None,
            timeout: std::time::Duration::from_secs(10),
            request_id: queued,
        });

        assert!(fetches.has_pending());
        assert!(!fetches.has_in_flight());

        let accepted = FetchRequestId::alloc(&mut counter);
        let _settle = fetches.accept(
            accepted,
            FetchRequestKey::new("GET", "https://example.test/accepted"),
        );
        assert!(fetches.has_in_flight());
    }

    #[test]
    fn refuse_live_io_records_only_in_a_hermetic_run() {
        let mut state = HostState::new(
            RuntimeResourceLimits::default(),
            chrono::Local::now().fixed_offset(),
            FetchAgent::default(),
        );
        // Not hermetic: the call is a no-op and reports "proceed".
        assert!(!state.refuse_live_io("fetch", "GET https://x/y"));
        assert!(state.hermetic.is_none());

        // Hermetic: the call refuses and records the breach with kind + target.
        state.hermetic = Some(HermeticRun::default());
        assert!(state.refuse_live_io("fetch", "GET https://x/y"));
        assert!(state.refuse_live_io("websocket", "wss://z"));
        assert_eq!(
            state.hermetic.as_ref().expect("BUG: set above").breaches,
            ["fetch: GET https://x/y", "websocket: wss://z"]
        );
    }

    fn secrets_of(tokens: &[(&str, &str)]) -> bmc_widget_protocol::CredentialSecrets {
        bmc_widget_protocol::CredentialSecrets::new(
            tokens
                .iter()
                .map(|(slot, token)| {
                    (
                        (*slot).to_owned(),
                        serde_json::json!({ "fields": { "token": token } }),
                    )
                })
                .collect(),
        )
    }

    #[test]
    fn only_a_socket_whose_spent_account_changed_is_closed() {
        let current = [("pool", "s3cr3t"), ("weather", "w3ather")];

        for (incoming, spent, closes, case) in [
            (
                vec![("pool", "r0tated"), ("weather", "w3ather")],
                "pool",
                true,
                "a rotated token",
            ),
            (
                vec![("weather", "w3ather")],
                "pool",
                true,
                "an unbound slot",
            ),
            (
                vec![("pool", "r0tated"), ("weather", "w3ather")],
                "weather",
                false,
                "another slot's change",
            ),
            (
                current.to_vec(),
                "pool",
                false,
                "an unchanged account, as after a rename",
            ),
        ] {
            let mut state = HostState::new(
                RuntimeResourceLimits::default(),
                chrono::Local::now().fixed_offset(),
                FetchAgent::default(),
            );
            state.credential_secrets = secrets_of(&current);
            let (msg_tx, msg_rx) = std::sync::mpsc::channel();
            let (_event_tx, event_rx) = std::sync::mpsc::channel();
            let ws_id = bmc_wasm_protocol::WebsocketId::from_wire(1).expect("BUG: 1 is a valid id");
            state.websockets.insert(
                ws_id,
                super::ActiveWebSocket {
                    msg_tx,
                    event_rx,
                    destination: super::WsDestination::Stub,
                    spent_slots: [spent.to_owned()].into(),
                    host_close: None,
                },
            );

            state.close_websockets_on_account_change(&secrets_of(&incoming));

            assert_eq!(
                state.websockets[&ws_id].host_close,
                closes.then_some(super::WsHostClose::AccountChanged),
                "{case} spending {spent:?}"
            );
            let expected_code = closes.then_some(super::WS_CLOSE_SERVICE_RESTART);
            assert_eq!(
                matches!(msg_rx.try_recv(), Ok(super::WsOutbound::Close(code)) if code == expected_code),
                closes,
                "{case}: the peer must be told exactly when the widget is",
            );
        }
    }

    /// A state carrying damage from two walks, as a settled widget has.
    fn state_with_damage() -> HostState {
        let mut state = HostState::new(
            RuntimeResourceLimits::default(),
            chrono::Local::now().fixed_offset(),
            FetchAgent::default(),
        );
        *state.layered.damage_mut() = DamageHistory::settled(&[Rect::new(0.0, 0.0, 40.0, 40.0)]);
        state
    }

    /// A state on the cadence of an animating widget with a cached tree, which
    /// is the only shape that replays instead of running the guest.
    fn state_that_would_replay() -> HostState {
        let mut state = state_with_damage();
        state.frame_schedule.has_active_animations = true;
        state.cached_tree = Some(crate::host_api::CachedTree::keyed(
            bmc_render::tree::Node::Spacer { flex: 1.0 },
            40.0,
            40.0,
        ));
        state
    }

    #[test]
    fn an_animating_widget_with_a_cached_tree_replays_it() {
        assert!(state_that_would_replay().will_replay_cached_tree());
    }

    /// A tap runs the guest, and the host asks before it clears — so ignoring
    /// the queue keeps the target for a guest that repaints only part of it.
    #[test]
    fn a_queued_touch_stops_the_replay() {
        let mut state = state_that_would_replay();
        state
            .walk
            .interaction
            .push_event(bmc_render::interaction::TouchEvent::Down { x: 1.0, y: 1.0 });

        assert!(!state.will_replay_cached_tree());
        assert!(
            !state
                .layered
                .damage()
                .frame_damage(1280.0, 480.0)
                .is_empty()
        );
    }

    /// `request_frame_after` elapsing runs the guest — every widget with a
    /// periodic refresh, a clock once a second.
    #[test]
    fn an_elapsed_deferred_deadline_stops_the_replay() {
        let mut state = state_that_would_replay();
        state.frame_schedule.deferred_wasm_render_at_ms = Some(1_000);

        state.monotonic_ms = 999;
        assert!(
            state.will_replay_cached_tree(),
            "the deadline has not come up yet"
        );

        state.monotonic_ms = 1_000;
        assert!(!state.will_replay_cached_tree());
    }

    fn schedule(animation_cadence_ms: u32) -> FrameScheduleState {
        let mut s = FrameScheduleState::new();
        s.animation_frame_delay_ms = animation_cadence_ms;
        s
    }

    #[test]
    fn pending_interaction_forces_immediate_wake() {
        let mut s = schedule(33);
        s.widget_delay_ms = Some(1_000);
        s.has_active_animations = false;
        s.interaction_pending = true;
        assert_eq!(s.effective_delay_ms(0), Some(0));
    }

    #[test]
    fn pending_interaction_outranks_animation_cadence() {
        let mut s = schedule(33);
        s.has_active_animations = true;
        s.interaction_pending = true;
        assert_eq!(s.effective_delay_ms(0), Some(0));
    }

    #[test]
    fn animation_caps_widget_delay() {
        let mut s = schedule(33);
        s.widget_delay_ms = Some(1_000);
        s.has_active_animations = true;
        assert_eq!(s.effective_delay_ms(0), Some(33));
    }

    #[test]
    fn shorter_widget_delay_wins_over_animation_cap() {
        let mut s = schedule(33);
        s.widget_delay_ms = Some(16);
        s.has_active_animations = true;
        assert_eq!(s.effective_delay_ms(0), Some(16));
    }

    /// An animation-only frame clears the delay with no guest run to re-request
    /// it, which is where a later hook could postpone a render already owed.
    #[test]
    fn a_deadline_survives_the_frame_that_cleared_its_delay() {
        let mut s = FrameScheduleState::new();
        s.request_frame_after(1_000, 0);
        assert_eq!(s.deferred_wasm_render_at_ms, Some(1_000));

        // An animation-only frame: no guest run, and the per-frame delay goes.
        s.begin_render_frame();
        assert_eq!(s.widget_delay_ms, None);

        // A touch or params hook asking for a far later frame.
        s.request_frame_after(60_000, 500);
        assert_eq!(
            s.deferred_wasm_render_at_ms,
            Some(1_000),
            "the render owed at t=1000 must not be pushed to t=60500"
        );
    }

    #[test]
    fn request_frame_after_is_soonest_wins() {
        // A tap's pending immediate frame is not downgraded
        // by a poll's later, delayed request.
        let mut s = FrameScheduleState::new();
        s.widget_delay_ms = Some(0);
        s.request_frame_after(500, 1_000);
        assert_eq!(s.widget_delay_ms, Some(0));

        let mut s = FrameScheduleState::new();
        s.request_frame_after(500, 1_000);
        assert_eq!(s.widget_delay_ms, Some(500));
        assert_eq!(s.deferred_wasm_render_at_ms, Some(1_500));
        s.request_frame_after(100, 2_000);
        assert_eq!(s.widget_delay_ms, Some(100));
        assert_eq!(
            s.deferred_wasm_render_at_ms,
            Some(1_500),
            "the earlier deadline is already overdue at t=2000; a shorter delay \
             asked for later does not push it out"
        );
        s.request_frame_after(900, 3_000);
        assert_eq!(s.widget_delay_ms, Some(100), "a later request is ignored");
    }

    #[test]
    fn animation_alone_uses_cadence() {
        let mut s = schedule(33);
        s.has_active_animations = true;
        assert_eq!(s.effective_delay_ms(0), Some(33));
    }

    #[test]
    fn idle_widget_request_passes_through() {
        let mut s = schedule(33);
        s.widget_delay_ms = Some(1_000);
        assert_eq!(s.effective_delay_ms(0), Some(1_000));
    }

    #[test]
    fn no_constraints_returns_none() {
        let s = schedule(33);
        assert_eq!(s.effective_delay_ms(0), None);
    }

    #[test]
    fn wants_next_frame_reflects_any_input() {
        let s = schedule(33);
        assert!(!s.wants_next_frame(0), "no inputs → no frame wanted");

        let mut s = schedule(33);
        s.widget_delay_ms = Some(100);
        assert!(s.wants_next_frame(0));

        let mut s = schedule(33);
        s.has_active_animations = true;
        assert!(s.wants_next_frame(0));

        let mut s = schedule(33);
        s.interaction_pending = true;
        assert!(s.wants_next_frame(0));
    }

    #[test]
    fn animation_only_requires_animations_and_no_widget_or_interaction() {
        let mut s = schedule(33);
        s.has_active_animations = true;
        assert!(s.is_animation_only_frame());

        let mut s = schedule(33);
        s.has_active_animations = true;
        s.interaction_pending = true;
        assert!(!s.is_animation_only_frame(), "interaction needs full WASM");

        let mut s = schedule(33);
        s.has_active_animations = true;
        s.widget_delay_ms = Some(0);
        assert!(
            !s.is_animation_only_frame(),
            "request_frame() is an immediate request and needs full WASM"
        );

        let mut s = schedule(33);
        s.has_active_animations = true;
        s.widget_delay_ms = Some(100);
        assert!(
            s.is_animation_only_frame(),
            "request_frame_after(n>0) defers the WASM run to its deadline; \
             animation frames before it replay the cached tree"
        );

        let s = schedule(33);
        assert!(
            !s.is_animation_only_frame(),
            "no animations → not even animatable"
        );
    }

    #[test]
    fn host_frame_delay_wakes_at_its_boundary_uncapped() {
        let mut s = schedule(33);
        s.host_frame_delay_ms = Some(1_000);
        assert_eq!(s.effective_delay_ms(0), Some(1_000));
        assert!(s.wants_next_frame(0));
        assert!(
            s.is_animation_only_frame(),
            "a time node replays the cached tree"
        );
    }

    #[test]
    fn animation_cadence_wins_over_host_frame_delay_when_both_present() {
        let mut s = schedule(33);
        s.host_frame_delay_ms = Some(1_000);
        s.has_active_animations = true;
        assert_eq!(s.effective_delay_ms(0), Some(33));
    }

    #[test]
    fn deferred_deadline_outlives_the_animation_frames_before_it() {
        let mut s = schedule(33);
        s.request_frame_after(1_000, 0);

        // Animation frames while the transition runs: the cached path cleared
        // the widget's request, so the deadline is the only wake left.
        s.begin_render_frame();
        s.has_active_animations = true;
        assert_eq!(s.effective_delay_ms(200), Some(33));

        // Transition finished. Without the deadline in the scheduler the widget
        // would stall here instead of rendering its next second.
        s.begin_render_frame();
        assert!(s.wants_next_frame(500));
        assert_eq!(s.effective_delay_ms(500), Some(500), "remaining, not 1000");
    }

    #[test]
    fn an_elapsed_deferred_deadline_wakes_immediately() {
        let mut s = schedule(33);
        s.request_frame_after(1_000, 0);
        s.begin_render_frame();
        assert_eq!(s.effective_delay_ms(1_200), Some(0));
        assert!(
            !s.is_animation_only_frame(),
            "the deadline is what forces the full WASM run"
        );
    }
}
