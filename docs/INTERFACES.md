# SwarmHUD crate interfaces (S1, updated for S2, S4, S5, S5b, S6, S7, S8 and S8b)

Each crate builds and tests on its own. Dependencies are explicit in Cargo.toml; there are no
hidden cross-dependencies. Only the app crate wires crates together.

| Crate | Depends on | Implemented in |
|---|---|---|
| swarmhud-proto | nothing | S1 message/fault/log formats; S4 beacon, frames, SWM1-Q/R HTTP, SW STAT/READY lines |
| swarmhud-transport | proto, signing, netif | S1 link policy; S4 one-link framing, Unix-domain switch, signed node, 3-node sim; S5 multi-link failover; S5b read-only discovery |
| swarmhud-netif | libc, core-foundation (macOS only) | S5b: read-only interface facts (getifaddrs, SystemConfiguration, SCDynamicStore, SIOCGIFMEDIA get) |
| swarmhud-signing | proto | S4 HMAC-SHA256, replay guards, SWM1 signing, KeyStore (memory + isolated Keychain) |
| swarmhud-runtime | nothing | S1 interface + RAM-tier policy + local-only check; S2 SimRuntime (labelled simulation); S3 local engine adapters (MLX, llama.cpp, Strata) |
| swarmhud-telemetry | libc (macOS only) | S2: live Mac readings (sysctl, IOKit, IOHID, SMC, host_statistics64, notify) + recorded replay |
| swarmhud-repair | signing, wasmtime 51 (runtime + cranelift only; no WASI) | S1 interface + test oracle; S6 sandboxed A/B hot-swap slot (not wired into the app yet) |
| swarmhud-heal | proto, signing, transport, repair | S7 self-heal orchestration (Owner/Doctor/Witness), loopback GET /swarm/status, swarmhud-s7-sim; S8 swarmhud-s8-net (3 processes, real IPv4 sockets, temporary Keychain); not wired into the app |
| swarmhud-tui | ratatui | S1 screen, themes, key map; S2 Option values, SIM tags, glyph sets |
| swarmhud (app, lib + bin) | all of the above + ratatui | S2 source wiring, swarm simulation, commands, 1 Hz live loop; S3 engine chat; S5 link view (--link / --link-log) |

## swarmhud-proto (llm.asm formats as types)
S4 adds four modules; each depends only on std and the items above (no I/O, no crypto: MAC inputs are built here and
signed in swarmhud-signing).
- beacon: BEACON_LEN 80, BODY_LEN 64, TAG_LEN 16, MAGIC "SWM1", VERSION 1, DOMAIN "SWM1-B", FLAG_SLOT 4,
  CLASS_NORMAL 1, CLASS_FAULT 2; node_mac(n) = 02:53:57:00:00:n, node_ip(n) = 10.77.0.(10+n);
  struct Beacon {class, node, health, run, boot, seq, ip, mac, port, code, flags, slot_gen, slot_crc} with body(),
  mac_input(body) = "SWM1-B" + body, with_tag(tag), decode(&[u8]) -> (Beacon, tag), check_fields() (beacon.inc sw_udp
  field rules) -> BeaconError {Length, Magic, Version, Node, Class, Health, Port, Flags, Slot, Mac, Ip}.
- net: BROADCAST, MIN_FRAME 14, MAX_FRAME 1522, BEACON_FRAME_LEN 122, TCP_WINDOW 2048, tcp_flags; checksum();
  beacon_frame(node, &beacon, ident) (Ethernet/IPv4/UDP 41435 broadcast, DF, TTL 64); parse_beacon_frame() -> BeaconFrame;
  struct TcpSegment {src, dst, sport, dport, seq, ack, flags, payload}; tcp_frame(), parse_tcp_frame() -> FrameError
  {Length, Shape, IpChecksum, L4Checksum}.
- rpc (SWM1-Q / SWM1-R over HTTP/1.1, http.inc): WIRE_MAX 1280, HEADER_MAX 512, X_SWARM_LEN 54, TAG_HEX_LEN 32;
  enum Route {Status, Msg, Fault, Patch}; struct XSwarm {src, dst, src_boot, dst_boot, counter} with value()/parse();
  q_mac_input(run, x, route, body); r_mac_input(qhash, code, body); struct Request {route, x, tag, body} with to_wire(pad);
  parse_request(buf, me) -> Result<Request, HttpError {Incomplete, Status(code)}> in http.inc check order;
  enum Response {Signed {code, x, tag, body}, Error(code)} with to_wire(); parse_response(buf, &x); receipt(id), parse_receipt().
- serial (log formats): STAT_FIELDS (32, swarm_ci.py FIELDS), ready_line(dev, n) "SW READY <dev> <n>", OFFLINE "SW OFFLINE",
  struct SwStat {values} get/set/line/parse; tx_hmac(kind, dst) "[TX ASK -> NODE 02] HMAC-SHA256"; enum Cinema, parse_cinema().
- Constants: BEACON_PORT = 41435, HTTP_PORT = 8080, MAX_BODY = 768, SELFTEST_INPUTS = 2501;
  paths::{STATUS, MSG, FAULT, PATCH} = /swarm/status, /swarm/msg, /swarm/fault, /swarm/patch;
  headers::{X_SWARM, X_SWARM_AUTH, SIGN_REQUEST = "SWM1-Q", SIGN_RESPONSE = "SWM1-R"}.
- enum Role {Local, Doctor, Witness, Owner}; enum Health {Boot, Healthy, Fault, Patching, Healed, Failed, Drain};
  enum Kind {Ask, Reply, Note, Sos, Result, Patch, Fault, Status}; each has as_str / parse / index / from_index
  in codec.inc table order. enum BeaconState {Seen=1, Stale=2, Offline=3, RejoinRequired=4}.
- struct SwarmMsg {from, to, id, reply_to, incident, kind, hops, text}: to_json() gives the fixed-order body
  {"v":1,"from":..,"to":..,"id":..,"reply_to":..,"incident":..,"kind":"..","hops":..,"text_hex":".."};
  parse(&[u8]) is a strict fixed-schema parser (no whitespace, key order fixed, lowercase hex, UTF-8 text,
  no leading zeros, 768-byte cap) returning ParseError.
- struct StatusHead {id, role, health, fault_code}: json_prefix(). The hardware fields that follow
  (model_ready, sim, profile, infer, uptime_ms, peer_count, die_c, ... tps10, bar_pct) are added in S4.
- struct FaultReport: to_json() in repair.inc field order, with DIAG_VECTORS
  [(0,0,0),(25,1,0),(1250,50,0),(2499,99,0),(2500,100,100)].
- mod log: rx_hmac_ok, node_prefix, FAULT_BANNER, inputs_failed, PATCHING_BANNER, forward_pass,
  reverse_pass, BANK_SWAP, crc_change, HEALED_BANNER, VERIFIED, verified_detail, throughput_bar
  (strings from cinema_view.inc).

## swarmhud-transport
Depends on swarmhud-proto and swarmhud-signing (S4).
- S1 policy (unchanged): enum LinkKind {Thunderbolt, Ethernet, WiFi}; PRIORITY; label(); struct LinkHealth; struct Datagram;
  enum TransportError; trait Transport; fn choose_link(&[LinkHealth]); NullTransport.
- link (S4): the one simulated link. Frames are carried as a 4-byte big-endian length + a 14..=1522-byte Ethernet
  frame (tests/live3term/wire.py). encode(frame); FrameReader {push, next_frame}; hello_frame(id, Role {Node, Tap})
  (SwarmHUD addition, EtherType 0x88b5, "SWHUB"); UnixLink {connect(path, id, role), send, send_raw, recv(timeout)};
  run_hub(UnixListener, idle_limit) -> HubStats {clients, frames, delivered, dropped}: a Unix-domain socket switch
  (broadcast to all nodes, unicast by destination MAC, a copy to taps, connection dropped on a bad length prefix).
  No TCP or UDP ports are opened.
- node (S4): SwarmNode, pure (frames in, frames out). new(NodeConfig {id, mask, boot, fault}, SwarmKeys);
  ready(dev); beacon() (signed, seq + 1; fault nodes send class 2 / health 2 / code 101 / slot 1 c88fa686);
  send(dst, kind, text, reply_to, incident, now) -> Result<frame, SendError {NotSeen, Busy, Invalid}>;
  on_frame(frame, now) -> frames to send; tick(now) -> resends; stat(now) -> SwStat; peer_seen(n), busy(n);
  public log (upstream lines), events (SwarmHUD diagnostics), inbox, stats (NodeStats).
- bin swarmhud-link-sim: run <dir> [ms] | hub | node | attack (the S4 three-node simulation; see docs/S4_REPORT.md).
- node (S5 addition): resend(dst, now) -> Option<frame>: the pending request's exact bytes, for a resend on a new link.
- keys_hex(&SwarmKeys) -> key-file text (S5 simulation key file, deleted at the end of a run).
- multilink (S5): LinkPolicy {heartbeat_ms 50, dead_ms 200, hold_ms 1000, min_probes 10, copy_window_ms 150};
  timeout_bound_ms() (dead + heartbeat), carrier_bound_ms(). rank(LinkKind); label(Option<LinkKind>) ("OFFLINE" for
  None). SwitchReason {Carrier, Timeout, Failback, Recover}; Switch {peer, from, to, at_ms, reason} (Display
  "SWITCH peer= from= to= reason="). LinkSelector (per peer; pure): new(policy), carrier(kind, up, now), heard(peer,
  kind, now), tick(now), active(peer), hud_link() (best active link across peers), carrier_up(kind), public switches and
  suppressed. MultiLinkNode {node: SwarmNode, sel, stats: MultiStats}: beacon(now) -> one signed beacon copied to every
  carrier-up link; on_frame(kind, frame, now) (copies of the same beacon on another link within copy_window count as
  link health only and never reach the replay guard); send(dst, kind, text, reply_to, incident, now) ->
  Result<(LinkKind, frame), MultiSendError {NoLink, Node}>; tick(now); carrier(kind, up, now) (a switch resends any
  in-flight request at once with the same bytes). One SwarmNode per node, so replay and counter state is shared by
  all links.
- switch (S5): one Unix-domain socket per simulated link (tb.sock, eth.sock, wifi.sock). Ctl {Up, Down, Blackhole, Cut,
  Quit}; parse_schedule("ms:cmd,..."); epoch_ms(); ack_frame(id); connect_node(path, id, wait) (a port counts as carrier
  only after the switch's hello ack); run_switch(UnixListener, t0, schedule) -> SwitchReport {stats, dropped_frames,
  log}. Down closes every node port and refuses new ones; Blackhole drops frames silently; Cut delivers half of the
  next request, then goes down. No NIC is touched and no TCP/UDP port is opened.
- simkit (S5): Res, write_keys / read_keys, Kids (spawn, wait_all, kill on drop: no stray processes).
- bin swarmhud-failover-sim: run <dir> | switch | node | attack (the S5 three-node, three-link failover simulation;
  writes node0N.log / .events / .links and summary.txt; see docs/S5_REPORT.md).

- discover (S5b, read-only): flags (UP, RUNNING, ... and names(f)); enum Class {Link(LinkKind), Ignored(reason)};
  classify(bsd, sc_type, display, iff) (Thunderbolt Bridge bridge* -> TB, Ethernet -> ETH, Wi-Fi -> WIFI, loopback,
  tunnels, AWDL, llw and other virtual interfaces ignored); Iface {name, class, flags, ipv4, media_active, sc_active,
  ...} with up(), running(), carrier(), link(); Snapshot::build(raw, sc, media) with links() -> [TB, ETH, WIFI] carrier,
  preferred() (the S5 priority) and report(); LinkEvent {kind, up, at_ms} and diff(prev, next, at_ms); DiscoveryFeed
  {new, state, apply(snapshot, &mut LinkSelector, now) -> (events, switches)}: feeds live carrier changes into the
  same S5 LinkSelector; trait InterfaceSource {snapshot()} with HostSource (this Mac) and test sources.
- bin swarmhud-discover [--watch SECS]: one read-only snapshot of every interface, its mapping and the selector choice;
  --watch prints LINK carrier events once a second. Read-only (getifaddrs, SystemConfiguration getters, SCDynamicStore
  reads, SIOCGIFMEDIA get).
- Live discovery is still OUT of the running HUD (as of S8b): the app keeps the SIMULATION link source by default
  (--link / --link-log only), and no node or HUD code calls discover. S8's swarmhud-s8-net uses real sockets on
  existing addresses but not discover; the verify scripts run swarmhud-discover read-only.

## swarmhud-netif (S5b)
The only crate besides telemetry with unsafe code (FFI, read-only). Nothing is ever set on an interface.
- struct RawIf {name, flags, ipv4, ...} and fn ifaddrs() -> io::Result<Vec<RawIf>> (getifaddrs).
- struct ScInfo {bsd, sc_type, display} and fn sc_interfaces() (SCNetworkInterfaceCopyAll getters, core-foundation 0.10).
- fn media_active(bsd) -> Option<bool>: SIOCGIFMEDIA get ioctl (struct ifmediareq is repr(C, packed(4)), 44 bytes;
  const-asserted SIOCGIFMEDIA == 0xC02C_6938), with the SCDynamicStore "Link Active" key as the fallback.
  Non-macOS builds return empty results.

## swarmhud-signing
Depends on swarmhud-proto. Pure Rust SHA-256/HMAC (no crypto crate), no network.
- sha: Sha256, sha256, hmac_sha256, ct_eq (constant time), hex, unhex, tag_hex (first 16 bytes as 32 lowercase hex).
- keys: SwarmKeys {run [16], beacon [32], pairs [3][32]} (Debug never prints keys; generate() from /dev/urandom);
  pair_index; KeyItem::new(swarm, account) -> service "org.swarmhud.swarm.<swarm>"; trait KeyStore {load, store, remove}
  -> KeyError {Missing, Corrupt, Store, Refused}; MemoryKeyStore; provision / load_keys / forget over accounts
  run, beacon, pair-1-2, pair-1-3, pair-2-3.
- keychain (S5): KeychainStore (KeyStore over the Security framework SecItem API through the security-framework crate:
  SecItemCopyMatching / SecItemAdd / SecItemUpdate / SecItemDelete; key bytes are passed in memory as CFData and never
  appear on any process argv). trait KeychainBackend {copy, add, update, delete}; KeychainTarget {DefaultUser,
  File(path)}; AddOutcome {Added, Duplicate} (store = add, then update on errSecDuplicateItem). KeychainStore::isolated
  (path) only accepts an absolute *.keychain / *.keychain-db path that is not login.keychain*, System.keychain*, or
  under /Library/Keychains, and names that file on every call; KeychainStore::user_default() (production) panics under
  cfg(test); KeychainStore::with_backend(target, backend) for tests (RecordingBackend records every call).
  run_tool(tool, args) is the only process spawn in the crate and records its argv (spawned_argv()); only
  "security delete-keychain <path>" is ever spawned (TempKeychain drop). TempKeychain::create(parent) makes a
  throw-away keychain with SecKeychainCreate and an in-memory random password (only used by an opt-in test that
  stays off).
- guard: BeaconGuard (beacon.inc sw_udp order, strict monotonic seq) -> BeaconReject; RpcSlot (http.inc counter rule:
  fresh / cached repeat / 401) -> Admit, CounterReject; MsgLedger (messages.inc ids: fresh / duplicate 202 / 409).
- swm1: Swm1::new(me, boot, keys): sign_beacon, request_tag, sign_request, verify_request -> qhash, sign_response,
  verify_response.
- S1 items kept for the app: Frame, Reject, trait Signer, UnimplementedSigner. The S1 KeyStore::pair_key and
  ReplayGuard traits are replaced by the items above.

## swarmhud-runtime
- enum RamTier {Small, Gb16, Gb32Plus}; ram_tier(bytes); default_model(tier) -> Option<ModelSpec>
  (16 GB: mlx-community/Qwen3.5-4B-MLX-4bit, S3 default; 32 GB+: mlx-community/Qwen3-30B-A3B-4bit).
- struct ModelSpec {id, short, ctx_max} (S3 polish: the hard-coded layers / kv_dtype were removed; the KV row is
  built from the loaded model, see model_info).
- model_info (S3-KV-LABEL): struct ModelInfo {name, layers, kv_layers, kv_type, weights_bytes, native_ctx, ctx_window,
  kv_heads, head_dim, source}; kv_row(engine) -> "32L (8 KV) BF16 (MLX)"; window(); kv_bytes(tokens);
  parse_hf_config(json) / mlx_dir_info(dir, name) (config.json text_config.* then top level; *.safetensors sizes);
  gguf_metadata(path) / gguf_info(path) (GGUF v2/v3 metadata, tensors never read); llama_kv_type(args) (-ctk/-ctv,
  default f16); arg_model(args); hub_roots / hf_snapshot_dir (local HF cache only); process::{listening_pid, args, cwd}
  (lsof/ps on this Mac, no network). KV_ROW_SIM = "-- (SIM)".
- HttpEngine::discover(spec) -> Result<ModelInfo, String>; load() stores it in RuntimeStats.model and sets ctx_max to
  the model's window (llama.cpp n_ctx from /props, else the native length) and weights_bytes to the size on disk.
- struct RuntimeStats {tps, peak_tps, ctx_pos, ctx_max, weights_bytes, kv_bytes, act_bytes, gen_tokens, turns, inferring, tps_history,
  engine, model: Option<ModelInfo>} (GEN and TURNS move while a reply streams).
- trait ModelRuntime { load; generate; stats; simulated() -> bool; available() -> bool; tick() }.
- is_local_endpoint(host): loopback or Unix socket only. NoModel: no source (UI shows "--").
- SimRuntime::new(ctx_max) / at(ctx_max, tick): SIMULATION, deterministic by tick; parameters SIM_TPS_TRACE,
  SIM_START, SIM_MEM_MIB live in this crate, not in the renderer. simulated() = true, so the UI tags it SIM.

## swarmhud-telemetry
- struct Snapshot {origin, chip, gpu_cores, mem_total_bytes, mem_used_bytes, page_size, gpu_temp_c, gpu_temp_src,
  gpu_busy_pct, thermal, os_version, arch}; every reading is an Option (None = unavailable, shown "--", never 0).
  to_record() / from_record(text, label): key=value recording format.
- enum Origin {Unavailable, Live, Recorded(label)}; enum Thermal {Nominal, Moderate, Heavy, Trapping, Sleeping}
  (notify levels 0-4; replaces NVIDIA P-states).
- trait Telemetry { snapshot(&mut self) -> Snapshot }.
- MacTelemetry (macOS, no root): sysctl (chip, memory, page size, macOS version, arch); IOAccelerator
  PerformanceStatistics "Device Utilization %" (GPU busy) and "gpu-core-count"; GPU temperature = mean of the IOHID
  temperature services whose name contains "GPU" (BotMachine M1: "GPU MTR Temp Sensor1/4"), else SMC Tg* float keys,
  else None; memory used = host_statistics64 (internal - purgeable + wired + compressor) x page (Activity Monitor
  "Memory Used"); thermal = notify state com.apple.system.thermalpressurelevel. Static facts are cached; a snapshot
  costs well under 1 ms.
- RecordedTelemetry(Snapshot): replay. NoTelemetry: everything None. probe(): every IOHID/SMC temperature sensor.

## swarmhud-repair
- enum Bank {A, B}; struct Digest {crc32, sha256}; struct TestReport {forward_pass, reverse_pass, total}; enum SlotError.
- trait Slot { build(bank, src); test(bank) -> TestReport; swap() -> Bank; rollback() -> Bank; digest(bank); active() }.
- oracle(x) = floor(x*100/2500); run_oracle(f) checks 0..=2500 forward and reverse
  (the staged bug x/2500*100 fails 2475 of 2501, the Doctor patch x*100/2500 passes).
- UnimplementedSlot: S1 stub. The app still holds UnimplementedSlot (HUD shows the locked S1 "OFF" states) until the
  S6 HUD wording is approved.
- S6 (#![forbid(unsafe_code)], safe wasmtime API only):
  - crc32::crc32(bytes): IEEE CRC-32 (check value 0xCBF43926).
  - sandbox: Sandbox {new(), compile(wasm) -> Module, instantiate(&Module) -> Running {call(x)}, call(&Module, x)}.
    No WASI and no Linker: instances get an empty import list and compile() refuses ANY import (listed module::name),
    so no filesystem, network, environment or clock. Requires export tps_bar(i32) -> i32. Limits per call
    (fresh Store + Instance): MEMORY_CAP_BYTES 65,536 (1 page), TABLE_CAP_ELEMENTS 64, 1 instance, 1 memory, 1 table,
    trap on failed growth, FUEL_PER_CALL 100,000, MAX_WASM_STACK 128 KiB; MAX_MODULE_BYTES 65,536 checked before parsing.
  - signed: repair_key(&SwarmKeys) = HMAC-SHA256(beacon key, "SWHUD-REPAIR-KEY-1"); load_repair_key(&dyn KeyStore,
    swarm). SignedModule {wasm, witness = SHA-256(wasm), mac = HMAC-SHA256(key, "SWHUD-REPAIR-1" || u32le len || wasm ||
    witness)}: sign, sign_with_witness, unsigned, verify(key) (size -> unsigned -> MAC -> witness -> wasm header; nothing
    is compiled), crc32().
  - slot: RepairSlot::open(key, Option<state path>) (an existing state file is fully re-verified: state CRC32, HMAC,
    witness, compile/imports, active CRC32, 2501+2501 vectors; anything off is refused); install(SignedModule) ->
    Installed {bank, generation, crc32, report, vector_time}; rollback() -> SlotStatus; tps_bar(x) -> Reading {value,
    bank, generation}; status() -> SlotStatus {active, generation, crc32, bank_a, bank_b}; run_vectors(&Module).
    Active pointer = RwLock<Arc<..>> snapshot (readers never block on an install); installs/rollbacks serialize on a
    Mutex; the file is written first (tmp + fsync + rename + dir fsync), then the pointer flips; generation +1 on every
    activation. Errors: enum RepairError {Oversized, Unsigned, BadMac, WitnessMismatch, Malformed, Imports, BadExport,
    FuelExhausted, Trap, Fault, TestFailed, Empty, NoRollback, Persist, Tampered}; on any error nothing changes.
  - fixtures: WAT text of the canonical fix, a byte-different equivalent (x/25), the staged bugs, loop, memory, import,
    signature and recursion cases (assembled by tests with the wat dev-dependency).

## swarmhud-tui
- struct ViewModel: identity (node, role, swarm, ip, port: configuration), model labels, ctx_max / kv_desc (model spec),
  telemetry Options, busy_history, rt: Option<RtView> (runtime values), uptime_s, link / crc / health Options,
  sim: SimFlags {runtime, swarm}, glyphs: GlyphSet {Full, Basic}, UI state (tab, focus, input, chat, effort, tools).
- The renderer holds no displayed numbers: every number comes from the ViewModel (tests/sources.rs renders with all
  sources unavailable and allows only static labels and configuration digits).
- SIM tags: row-0 " SIM: runtime, swarm " legend; INFERENCE card " SIM "; "QMD TENSOR GRAPH SIM"; memory legend "SIM";
  RING-0 " NET SIM "; chat bottom border " TRANSCRIPT SIM ". Shown only for parts whose source is simulated.
- HUD: framed title bar, then a stack of bordered sections on shared border lines; plots = y-axis gutter (labels from
  the ViewModel: busy_axis_max, RtView.tps_axis_max), dotted gridlines, solid " ▄█" columns with one-column gaps.
- GlyphSet {Full, Basic}: both render charts with " ▄█" only, since the default font PxPlus IBM VGA 8x16 lacks ▂▃▅▆▇;
  tests/glyphs.rs checks every rendered cell against the checked-in PxPlus cmap.
- NodeScreen { vm, theme }: ratatui Widget drawing the whole screen; window_title(vm) for OSC 2.
- Theme::new(ThemeId, ColorMode); ThemeId {Huddy, Matrix, Fault}; ColorMode {TrueColor, Ansi256} with detect().
- keys: enum Key, enum Action, map_key(Key) -> Action (pure).
- MIN_WIDTH x MIN_HEIGHT = 100 x 30; below that a size notice is drawn.

## swarmhud (app)
- Inputs {cfg, snap, busy, uptime_s, runtime: Option<(RuntimeStats, simulated)>, swarm: Option<(SwarmState, simulated)>,
  io_desc, glyphs}; build_view(&Inputs, &UiState) -> ViewModel; golden_view(&Fixture, GlyphSet).
- sim::SwarmSim::state(cfg, snap, model, prefix) -> SwarmState {link, crc, health, transcript}: SIMULATION of the
  Node 01 repair story (parameters SIM_CRC, SIM_FAILED_INPUTS, SIM_GEN, SIM_THROUGHPUT_PCT); banner chip / macOS come
  from live telemetry.
- Fixture {snap, busy, uptime_s}: parse / to_record (golden/fixtures/botmachine_telemetry.txt, recorded on BotMachine).
- BusyHistory (64 samples, unavailable samples skipped); glyph_mode(flag, SWARMHUD_GLYPHS, TERM_PROGRAM);
  submit(line, &mut UiState, net) -> Effect (pure slash-command handler; /help documents Ctrl+T and F5-F7).
- render_buffer / buffer_text / buffer_styles / buffer_json (golden snapshots and the PNG cell dump).
- Binary: 1 Hz scheduled telemetry tick (poll timeout = time to the next tick); rebuilds the ViewModel and redraws only
  when it changed, or on input / resize. CLI: --theme, --glyphs, --telemetry live|none, --fixture, --no-sim, --node 1|2|3,
  --link, --link-log, --engine KIND [--engine-url URL] [--engine-model ID] [--engine-chat PROMPT [--render OUT.json]],
  --dump-json / --dump-text THEME [COLSxROWS], --record-telemetry N, --telemetry-json, --dump-telemetry N,
  --telemetry-probe, --help (S8b; see "CLI conventions" below).
- S5: apply_link(&mut ViewModel, Option<LinkKind>) (NET line shows TB / ETH / WIFI ... LIVE, or OFFLINE ... DOWN with
  the existing unknown CRC/health tokens); parse_link("tb|eth|wifi|offline"); link_from_log(text) (the last
  "<ms> HUD X" line of a node0N.links file). CLI: --link tb|eth|wifi|offline and --link-log NODE.links (re-read on
  every live view) for both the dump and the live paths. Without them the view is unchanged.

## swarmhud-heal (S7)

Self-heal orchestration over the real S4/S5 transport (signed MultiLinkNode messages) and the real S6 RepairSlot. Not
wired into the app or the HUD (the HUD stays F2 OFF / F3 [OFF]; no new HUD state or wording is proposed in S7 beyond the
pending S6 F2/F3 proposal). Roles: Doctor = node 1, Witness = node 2, Owner = node 3. All repair traffic uses incident 1.

- wire: INCIDENT=1, CHUNK=160 (base64 chars per note, so every text stays within the S4 192-byte printable limit);
  b64/unb64; pack/unpack (wasm || witness sha256 || HMAC tag of the S6 SignedModule); chunks(tag, &SignedModule) and
  Reassembly; enum Msg with text()/parse(). Message texts (S4 kind in brackets):
    [sos]    SOS tps_bar fail=F/T bank=A gen=G crc=HEX src=x/2500*100 vec=x:want:got,... (5 failing vectors)
    [note]   PATCH i/n BASE64            (Doctor -> Owner; the signed module, 1 part for the 49-byte fixture)
    [note]   WITNESS i/n BASE64          (Owner -> Witness; the installed signed module)
    [note]   CLAIM bank=B gen=G crc=HEX witness=HEX
    [note]   VERDICT AGREE gen=G crc=HEX fwd=N rev=N | VERDICT DISAGREE gen=G reason=witness-hash|crc32|BadMac|vectors
    [note]   ROLLBACK bank=A gen=G crc=HEX reason=TEXT   (Owner -> Witness, after a DISAGREE)
    [result] RESULT HEALED|REFUSED|ROLLBACK|FAILED bank= gen= crc= detail=   (Owner -> Doctor)
- agents: DOCTOR/WITNESS/OWNER, PATCH_DUE_MS=4000, VERDICT_DUE_MS=4000, MAX_ATTEMPTS (from repair), PROBE inputs.
  trait Agent { on_msg, tick, drain_out, drain_log, status_json, as_any }.
  Owner::new(key, OwnerFaults, selftest_at): seeds the factory image (buggy x/2500*100) on bank A gen 1, self-tests the
  2501 vectors, sends the SOS, installs a verified patch with RepairSlot::install (A->B, 2501+2501 vectors, gen and
  CRC32), notifies the Witness, rolls back on DISAGREE, re-sends the SOS / CLAIM on PATCH_DUE_MS / VERDICT_DUE_MS
  timeouts (bounded by MAX_ATTEMPTS). A refused patch leaves the slot unchanged and the Owner waits for a corrected one.
  Doctor::new(key, DoctorMode::{Good, BadFirst, ForgeFirst}, think_ms): verifies the SOS, signs the canonical fixture
  x*100/2500 (no live codegen; no local engine in S7, so no chat explanation) with the repair key, re-sends its last
  patch on a repeated SOS and a corrected one on RESULT REFUSED. Witness::new(key, boot_ms): its own RepairSlot sandbox
  re-runs 2501+2501 vectors, checks the witness hash and CRC32, answers a signed VERDICT, serves its status JSON.
  Repair key = HMAC-SHA256(swarm beacon key, "SWHUD-REPAIR-KEY-1").
- endpoint: Endpoint::new(MultiLinkNode, Box<dyn Agent>); step(now) feeds delivered messages to the agent, ticks it and
  sends one outstanding request per peer (S4 rule) from per-destination queues; logs "S7 TX dst= kind= link= text= bytes=".
- status_http: bind_loopback() (127.0.0.1:0, asserted loopback), serve(listener, body, stop): GET /swarm/status -> 200
  application/json, other GET paths -> 404, other methods -> 405; get(port, path) test client.
- bin swarmhud-s7-sim: run DIR [scenario...] | switch | node | attack. Scenarios: heal, bad-patch, forged, replay,
  disagree, drop-doctor, drop-witness, failover. Each run spawns 3 node processes and 3 link switches (TB/ETH/WIFI, Unix
  sockets in DIR), polls GET /swarm/status every 100 ms (status_timeline.txt, status.json), writes per-node .s7/.events/
  .log files and summary.txt ("S7_SIM PASS|FAIL"). Keys are per-run files deleted afterwards; no keychain is used.

### GET /swarm/status (Witness, 127.0.0.1 only)

Upstream llm.asm sim-branch field order (messages.inc) is kept byte-for-byte for the shared prefix. The Witness runs no
model and holds no live repair slot of its own, so the upstream sample and slot fields (tps10 .. max_gap_ms) are null;
SwarmHUD appends one extension object, "verify", with the Witness's verified view of the Owner's slot:

    {"v":1,"id":2,"role":"witness","health":"HEALTHY","fault_code":0,"model_ready":false,"sim":true,"profile":"CPU_SIM",
     "infer":0,"uptime_ms":N,"peer_count":N,"sample_age_ms":null,"die_c":null,"temp_src":null,"pstate":null,
     "pstate_age_ms":null,"gpu_busy_pct":null,"busy_src":null,"vram_total_mib":null,"vram_used_mib":null,
     "tps10":null,"tps_age_ms":null,"sample_id":null,"bar_pct":null,"sample_gen":null,"ctx_pos":null,"ctx_max":null,
     "slot":null,"gen":null,"crc32":null,"incident":null,"attempt":null,"tested":null,"max_gap_ms":null,
     "verify":{"state":"IDLE"|"VERIFIED"|"DISAGREE"|"ROLLED_BACK","owner":3,"slot":"tps_bar","bank":"A"|"B"|null,
               "gen":N|null,"crc32":"hex8"|null,"witness_sha256":"hex64"|null,"forward":N,"reverse":N,"inputs":2501,
               "reason":"..."|null,"verdicts":N,"at_ms":N|null,"verify_ms":F|null}}

Upstream clients that read the prefix fields are unaffected; "verify" is the only addition (decision pending).

- S8d HUD display check (crates/repair/src/slot.rs read_live(path, None), called from crates/app read_slot /
  SlotWatch): intentionally does not verify the module HMAC. It is display-only, and reading the Keychain from the
  HUD would trigger macOS Keychain prompts on every ad-hoc-signed binary rebuild. The display check still requires
  a non-zero MAC (verify_unkeyed), a matching SHA-256 witness, the state CRC32, compile/import checks, the active
  CRC32 and a fresh 2501+2501 self-test. The execution/load path enforces full HMAC-SHA256 verification with the
  repair key derived from the Keychain keys (load_repair_key): RepairSlot::open re-verifies every bank of a state
  file with SignedModule::verify(key) (BadMac refused), RepairSlot::install and RepairSlot::seed verify before
  compiling, and the heal Witness verifies each received module with SignedModule::verify (agents.rs). A slot file
  with a valid witness but a forged MAC is refused there (test forged_mac_with_valid_witness_is_refused_by_the_execution_path).

### swarmhud-repair additions (S7)

RepairSlot::seed(signed) loads an empty slot as bank A gen 1 without the vector gate (the factory image, used to model
the buggy Owner); self_test() runs the vectors on the active bank; signed(bank) returns a bank's SignedModule.
fixtures::CANONICAL_WASM / BUGGY_WASM are the 49-byte binaries of the two WAT fixtures (CRC32 addd3577 / c331a0ec).

## S8 additions

### swarmhud-heal
- agents::witness_reason(detail) -> String: the Owner's rollback reason for a Witness DISAGREE detail, "witness-" plus
  the detail without doubling a detail that already starts with "witness-". The witness-hash case is now
  "reason=witness-hash" (was "witness-witness-hash"). Internal status text only; no HUD wording changed. Covered by
  agents::tests::witness_reason_is_not_doubled, tests/s7_heal.rs f4 (Owner log has "reason=witness-hash"; no
  "witness-witness-" in any node log or the status JSON) and the swarmhud-s7-sim disagree check.
- bin swarmhud-s8-net (S8): the S7 heal scenario on three separate node processes over real IPv4 sockets, no switch
  or relay process.
  - run DIR RUNS PRIMARY_IPV4: RUNS consecutive runs in DIR/runN/. PRIMARY_IPV4 = en5's address (links en5 primary,
    lo0 fallback) or 127.0.0.1 (lo0a primary, lo0b fallback: two separate socket sets on 127.0.0.1).
  - node DIR ID KEYCHAIN SWARM BOOT T0 END PRIMARY_IPV4 (spawned by run); kc-probe DIR (keychain round trip + search
    list check).
  - Links: each node binds one UDP socket per link and peer (bound to an existing address, port 0) and connect(2)s it
    to that peer's socket, so the kernel delivers only that peer's datagrams. Frames are the unchanged S4/S5 frames
    (<= 1522 bytes, one per datagram); beacons go to both peers. The primary link uses the S5 ETH slot, the fallback
    the WIFI slot (ETH outranks WIFI), and the primary carrier comes up 300 ms before the fallback so every peer
    recovers onto the primary. Sends are non-blocking.
  - Failover: the Doctor closes its primary sockets instead of sending the PATCH request (frame lost at the socket
    layer), drops the primary carrier (S5 selector: reason=Carrier), and the in-flight request is resent byte for byte
    on the fallback; the Owner and Witness fail over by beacon timeout. 2500 ms later the Doctor re-binds the same
    addresses and ports and the selector fails back after its hysteresis (hold 1000 ms, 10 beacons).
  - Keys: the run creates a temporary keychain file per run (signing::keychain::TempKeychain: SecKeychainCreate with a
    random in-memory password, inside DIR/runN/), writes the 5 swarm items with SecItemAdd naming that file
    (KeychainStore::isolated + keys::provision), and every node reads them with SecItemCopyMatching naming that file
    (keys::load_keys). No key file, no key on argv or environment. Teardown: keys::forget (SecItemDelete x5), then
    "security delete-keychain <path>". The user search list and default keychain are never set; the run compares
    them at create, while running and after teardown.
  - Witness: GET /swarm/status on 127.0.0.1 (status_http, unchanged); the run polls it every 50 ms and probes
    /swarm/fault (404).
  - Files per run: nodeNN.s8 (agent + S8 lines), nodeNN.events, nodeNN.log, nodeNN.ports, peers.txt, sockets.txt and
    sockets_unique.txt (lsof), status.json, status_timeline.txt, keychain_proof.txt; DIR/summary.txt ends with
    "S8_NET PASS|FAIL runs=N failed_checks=N".

### Fleet (drafts, S8)
- tools/fleet/swarmhud-fleet.zsh install|undo MAC [PAYLOAD]: checks Darwin/arm64, LocalHostName prefix = MAC and the
  david account, prints the plan, reads a typed approval phrase on stdin ("INSTALL SWARMHUD S8 ON <MAC>" /
  "UNDO SWARMHUD S8 ON <MAC>"), then installs ~/.local/share/swarmhud-s8 (binaries + manifest),
  ~/.config/swarmhud/node-s8.conf and ~/.local/bin/swarmhud, or removes exactly what the manifest recorded.
- tools/fleet/swarmhud-s8-payload.tgz: swarmhud, swarmhud-discover, swarmhud-s7-sim, swarmhud-s8-net, README.txt,
  SHA256SUMS (reproducible tar: fixed mtime, root:wheel, gzip -n).
- tools/s8_fleet_build.sh renders docs/S8_FLEET_PASTE_BLOCKS.md with the real pins; tools/s8_fleet_fixture_test.sh
  lints and fixture-tests every block.

## S8b additions

### CLI conventions (all six binaries)
- swarmhud, swarmhud-discover, swarmhud-failover-sim, swarmhud-link-sim, swarmhud-s7-sim, swarmhud-s8-net:
  --help / -h (the sims also accept "help") print the full usage on stdout and exit 0. A usage error prints
  "<bin>: <reason>" (unknown argument '<x>', unknown command '<x>', invalid value '<v>' for <flag>, <flag> needs a
  value, --engine-url needs --engine KIND before it, ...) and then the usage on stderr, exit 2. No command at all
  (sims) prints the usage on stderr, exit 2. Runtime failures keep exit 1 ("missing argument N (see --help)").
- The sim usages list the internal subcommands their run mode spawns (no ".." placeholders).
- swarmhud --dump-json|--dump-text THEME [COLSxROWS]: the size is optional (default 128x40); only a value that parses
  as COLSxROWS is consumed, so an option right after the theme is no longer swallowed.
- The live HUD needs a TTY on stdin and stdout; otherwise it exits 1 with "swarmhud: the HUD needs an interactive
  terminal ..." (was a raw "Os { code: 6 ... }" error).
- Tests: crates/app/tests/s8b_cli.rs (4), crates/heal/tests/s8b_cli.rs (1), crates/transport/tests/s8b_cli.rs (2).

### Fleet: Application Firewall step (drafts)
- tools/fleet/swarmhud-fleet.zsh, AlphaPro / AirHub / AirClient only (BotMachine never reads or touches the firewall):
  - Plan: prints socketfilterfw --getglobalstate and --getstealthmode. Off (State = 0): the step is skipped and the
    output says so; the manifest gets "fwskip off off". On (State = 1 or 2): the prior rule of the node binary only,
    $BASE/bin/swarmhud-s8-net, is read from --listapps (none | allowed | blocked).
  - Approval: after "INSTALL SWARMHUD S8 ON <MAC>", a second phrase "ALLOW SWARMHUD S8 NODE THROUGH FIREWALL ON <MAC>"
    is asked only when the firewall is on and the rule is not already allowed. A wrong phrase stops before anything
    is changed (exit 4).
  - Change: the manifest line "fw <node_bin> <prior>" is written first, then sudo socketfilterfw --add (only when the
    prior rule was none) and --unblockapp <node_bin>. The global state and stealth mode are re-read and must be
    unchanged; the rule must now be allowed (exit 7 otherwise). No --set* option is ever used.
  - Undo: if the current rule differs from the recorded prior one, "REMOVE SWARMHUD S8 NODE FROM FIREWALL ON <MAC>"
    is asked after the undo phrase, then the prior rule is restored before any file is removed: none -> --remove;
    blocked -> --blockapp (plus --add if the rule vanished); allowed -> --unblockapp (plus --add if it vanished).
    Firewall off at install, untouched, or already in its prior state: skipped, and the output says so.
  - Exit codes: 2 usage, 3 already installed, 4 phrase mismatch, 5 payload SHA256SUMS, 6 firewall state unreadable or
    unrecognised, 7 firewall state or rule not as expected, 10-12 wrong OS / CPU / Mac / account.
  - Fixture hook: SWARMHUD_FLEET_FIXTURE_FW replaces the socketfilterfw path only when HOME matches
    */tmp/s8fleet_fx/home-* (the fixture homes on BotMachine); ignored everywhere else (tested).
- The rule is tied to the binary (path + code signature): every SwarmHUD update re-runs the firewall step.
- tools/s8_fleet_build.sh ad-hoc signs every payload binary with codesign -s - --force -i com.davidrush.swarmhud.node,
  checks codesign --verify --strict and Identifier=com.davidrush.swarmhud.node, then re-pins the paste blocks.
- tools/s8_fleet_fixture_test.sh adds sudo and socketfilterfw fixture shims (state file: global=, stealth=, one
  "app <path> allowed|blocked" line per rule) and covers firewall on / off / existing blocked / existing allowed,
  wrong firewall phrases, a failed sudo mid-install, the BotMachine block never touching the firewall, and the hook
  being ignored outside the fixture homes.
- tools/s8b_verify.sh: the S8b gate (plain bm-gate slot under nice).


## S9: any number of Macs, user-chosen roles (`swarmhud_heal::cluster`)

- Config (`~/.config/swarmhud/node-s8.conf`): `host=` (or `mac=`), `roles=` (any non-empty subset of Owner, Doctor,
  Witness, e.g. `roles=Owner,Doctor,Witness`), optional `peers=` (comma list). Legacy S8 `node=`/`role=` lines are ignored.
- Node id: `node_id_for_host(h)` = first 4 bytes (big-endian) of SHA-256("swarmhud-s9-node" NUL lowercase host without
  ".local"), never 0. The fleet script's `node_id9` derives the same id (AlphaPro b08c5cb7, AirHub 7463f792, AirClient
  a3c1c12a). The hard-wired 1 Doctor / 2 Witness / 3 Owner mapping is not used by this layer (the S7/S8 three-node
  runners keep it for their locked tests).
- `Registry`: config peers (dark, no roles until seen) + discovery (`observe`, `dark`, `leave`); `Mode::Local` when no
  peer is known.
- `HealCoordinator`: per-Owner rounds. Needs a reachable Doctor and a reachable Witness on Macs other than the faulty
  Owner (its own roles never count); otherwise `Held(missing)`, no install, slot unchanged. First verified Doctor patch
  wins, later ones are `IgnoredDuplicate`. Commit needs `agree * 2 > reachable off-host Witnesses`; a DISAGREE majority
  or a complete split vote rolls back. Join/leave/dark re-evaluates open rounds (`membership_changed`).
- `status_json` (S9 fields for GET /swarm/status): `mode` local|swarm, `self_heal` unavailable|not_owner|ready|held,
  `missing_roles` e.g. ["Doctor"], ["Witness"], ["Doctor", "Witness"], plus per-Owner rows.
- `hud_self_heal` is the HUD state model (LocalUnavailable / NotOwner / Ready / Missing). No HUD wording is wired yet:
  proposed NET-line wording is in golden/png/s9/ awaiting David's OK.
- Not wired yet: the S8 net node binary does not run the coordinator; the coordinator's `SlotView` models the slot
  outcome, while the real install still goes through `RepairSlot` (HMAC-checked) in the S7 Owner.

### S9 pass 2: live node binary and HUD NET line (proposal)

- `swarmhud-s8-net s9-run <abs dir>` (driven by `tools/s9_verify.sh`) spawns real `swarmhud-s8-net s9-node` processes
  on 127.0.0.1 UDP. Each node loads `host=`, `roles=`, `peers=` and `addr.<host>=` from its config, gets its id from
  `node_id_for_host`, beacons signed HELLOs (a peer is reachable on HELLO and dark after 900 ms of silence), runs
  `HealCoordinator`, and serves GET /swarm/status (S9 fields) on 127.0.0.1. Datagrams are HMAC-SHA256 signed with the
  repair key loaded by SecItemCopyMatching from a per-scenario temporary keychain. The Doctor patch is the canonical
  S7 fixture, and the Witness vote comes from `vote=` (the split scenario injects one DISAGREE).
- The S8 `run`/`node` commands and the S7 sim still use the fixed 1 Doctor / 2 Witness / 3 Owner mapping, unchanged.
- HUD: `swarmhud --s9-net local|hold:doctor|hold:witness|hold:doctor+witness` or `--s9-status PATH` (a saved
  /swarm/status body, re-read with each view) replaces only the RING-0 NET line. With neither flag the line is today's
  exact NET line, and all locked goldens are unchanged. This is a proposal pending David's OK: nothing is in
  golden/approved_changes.toml or the S2 manifest. `tools/s9_hud_render_check.sh` checks that the real binary matches
  the golden/png/s9 mockups byte for byte and that the default render matches the locked default dump.
- The HUD trusts the status body it is given and does no HMAC check, like the S8d slot display. It only displays state.
