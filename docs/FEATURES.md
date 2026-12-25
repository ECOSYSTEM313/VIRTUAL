# Feature status

This matrix reflects the current source tree, not the aspirational MVP notes.

## Working

| Area | Current implementation |
|---|---|
| Decks and clips | Four decks, eight persistent slots per deck and eight scene launches |
| Import | File/folder drag/drop, bounded recursive scanning, deterministic slot assignment, probing, thumbnails, first-frame launch previews, movie metadata and PNG/JPEG stills |
| Codecs | Direct HAP family path plus FFmpeg fallback for conventional codecs |
| Cameras | AVFoundation discovery/manual ID, requested size/FPS and any-deck assignment |
| Generators | 38 procedural deck sources: recursive 2D/3D shapes, sound-drawn spectrum and oscilloscope pictures, moving scenes (tunnel, starfield, plexus, flow field, attractors) and full-frame fields (plasma, liquid, Julia set, cells, reaction-diffusion). Palettes, glow, kaleidoscope, trails, echoes, tempo sync, beat pulse and three modulators; ready-made looks, Surprise me, Mutate with Back, and saved looks that cues can recall — see [generators](GENERATORS.md) |
| Playback | Play, pause, restart, freeze, seek, loop/one-shot, 0.25–4× speed and per-slot In/Out ranges |
| Timing | Exact timestamps, bounded keyframe indexes, indexed conventional-codec reopen, bounded schedulers and generation-safe stale-frame rejection |
| Triggering | Immediate, next-beat and next-bar clip/scene launches, per-slot restart/resume and BPM-relative beat duration |
| Mixing | Independent A/B composites, 35 blend modes, Solo/Bypass, transforms, crop/source modes, linear/equal-power crossfade, master opacity and blackout |
| Output | Offscreen preset/custom program target, clean second window, display selection, aspect preservation, enable/fullscreen, calibration overlays and surface-health diagnostics |
| Built-in deck effects | Fused Geometry UV prepass plus Color + Levels and Stylize + Key groups; only Color/Stylize change relative pixel order. Includes grading, mirror, fractal fold (plus spiral, Kali and Koch fold variants), neon, jitter, edges, bit reduction, black light, pixelate, luma key and bloom |
| Keying | Keying Studio on any deck: chroma, exact color, dark or bright keys, a one-click search for the screen color, matte cleaning, shrink/grow, feather, spill removal, edge color repair, garbage and holdout areas, a difference key against a clean plate taken from the deck, light wrap from the layers beneath, and a view of every stage |
| Color | Color Studio on any deck, master slot or adjustment layer: exposure, white balance, contrast, lift/gamma/gain wheels, `.cube` lookup tables and six looks; 16-bit deck pictures; waveform, RGB parade, vectorscope and histogram for Program and the timeline preview |
| Node patches | One patch per deck of up to 32 nodes: every deck effect, blends, masks, transforms, drawn shapes and the layers beneath; templates, undo, a live picture of the selected node, MIDI and modulation of node settings |
| Adjustment layers and nesting | Adjustment decks and timeline clips that treat the picture beneath them; sequences inside sequences with sound, up to four deep, in preview, export and live playback |
| Master effects and packages | Two reorderable slots with separable blur, persistent feedback/trails or registry-discovered one/two-pass WGSL packages; grouped controls, one-click looks, stable parameter identity, last-known-good reload and Recursive 2D, Fractal Volume 3D and Hyper Recursion 4D+ packages |
| Modulation | Three LFOs and eight bipolar routes per deck across 18 continuous effect destinations |
| OSC | Bounded OSC 1.0 UDP input/output, nested bundles, NTP-timetag scheduling, initial state snapshots, live health counters and origin-aware routes for mixer, decks, clips, scenes, tempo and output |
| Musical control | Manual BPM, Tap, half/double, beat/bar phase and synchronized LFO divisions |
| Clip envelopes | Up to eight per-clip curves over the clip's play range driving its deck, the crossfader or master; linear, smooth, step and exponential segments, ramp and gate shapes, saved with the project |
| Timeline looks | Per-clip opacity, motion, crop and 24 effect amounts with keyframes (linear, smooth, step, exponential), picture and sound fades, and dissolve, dip, wipe, push and zoom transitions with easing and audio cross-fades; the same result live, in the Program preview and in movie export |
| Cues and snapshots | An ordered cue list with Go, Next, Previous, Hold and Cancel; immediate, beat, bar, timed-follow and timeline-frame starts; clip, scene, snapshot, timeline, blackout, freeze and tempo actions; mix snapshots with partial recall and fades that give way to the operator; rehearsal without touching Program; a large cue strip in Show Mode; per-cue warnings; keyboard, MIDI, OSC and journaling |
| Show preparation | A show check with accepted exceptions, a signed-off checklist saved with the show and a JSON report; show packs with every media file and non-bundled effect, a checksum manifest and a check of the copy |
| Audio modulation | Native input capture with interface channel selection, bounded queue, RMS/FFT bands, 8-band spectrum EQ with per-band gain and dB scale, transient, adaptive normalization, live meters, band-to-control mappings (continuous, trigger, gate) and thirteen audio plus beat/bar matrix sources |
| Persistence | Atomic background save with persistent pending/failure status, save-before-open, autosave, recovery, asynchronous restore, automatic v1–v5-to-v6 loading, show-folder-relative media paths, stable project/take identity, deterministic seeds, active graph metadata and missing-media relinking |
| Operator safety | Selected-deck primary editor, direct deck-row targeting, Show Mode performance lock enforced at UI and action level, fixed (non-scrolling) emergency toolbar, preflight rail covering devices, effects and saves, text-safe keyboard shortcuts and button/keyboard clip deletion |
| Diagnostics | FPS, decoder drop/repeat/late counters, RGBA allocation/reuse/live/discard telemetry, output surface state, presentation skips/recovery and display-topology changes |

## Partial foundations

| Area | Present | Still required |
|---|---|---|
| MIDI | Native device discovery/input, reconnect, learn UI, activity/drop diagnostics, absolute/momentary/toggle/relative modes, editable ranges, soft takeover, broad target routing, persistence, and beat-clock sync in and out with transport, Song Position and timing telemetry | Controller feedback output (LED/motorised state) and physical-controller soak validation |
| Audio analysis | Gain, noise floor, attack/release, normalization, band and transient analysis | Show-device disconnect/soak validation |
| Effects system | Three persisted built-in deck groups, two persisted package-capable master slots, one stateless package slot per deck, common bypass/dry-wet/reset, stable deck-package modulation/MIDI/OSC identities, visible branch-culling counters, per-deck GPU pass timing, five factory deck presets, bounded ping-pong blur, reset-safe feedback history, named persistence, generation-safe last-known-good hot reload, three master LFOs, eight custom-parameter routes, generated MIDI learn, an atomic one/two-pass master sequence and optional fixed per-slot custom history | Versioned shared WGSL modules, typed N-pass fragment graph, capability-gated HDR intermediates and budgeted compute/state resources |
| Output routing | Shared operator/output presentation, connected-display selection, persisted descriptor, topology polling and surface recovery diagnostics | Stronger identity across display topology changes and show-machine soak testing |
| Performance | Bounded workers, reusable CPU RGBA frame leases, 29.5 MB maximum first-frame cache, capped keyframe indexes, deterministic decoder faults and accelerated/extended soak coverage | Physical-media and show-machine soak certification |
| Typed graph runtime | Versioned typed node contracts, six rate domains, validation, explicit feedback rules, deterministic scheduling, immutable plans, resource lifetime reuse and GPU/memory budgets; the 11-node four-deck graph lowers to authoritative fused-composite, master-effect and output stages | Add executors beyond the compatibility graph, complete color/resolution inference and independently execute nodes that cannot be fused |
| Live transactions | Isolated shadow graphs, all-or-nothing preparation, last-known-good retention and frame/beat/bar/timecode commit scheduling | An editor for the show graph itself (deck patches have one), prewarming and live operator commit controls |
| Performance replay | Serializable show commands, session state, checkpoints, deterministic replay and versioned JSONL journals; operators can start named takes, add labeled timeline markers, scrub full journal history into named branches, safely manage take metadata, export/archive unique bundle copies and edit scoped deterministic seeds | Add marker editing and carry takes in show packs |

The current shader/package boundary and the phased per-deck upgrade are detailed
in [Shader system](SHADER_SYSTEM.md). Stateless algorithmic packages now run on
either a deck or master through the implemented precomposition seam and
target-specific `deck-v1` GPU contract.

## Not implemented

- External timecode (LTC/MTC) input, cue groups and an isolated picture of the next cue
- OSC route expansion/discovery and Syphon/Spout
- Configurable keyboard shortcuts and MIDI controller feedback
- Timeline titles, drawn masks and curves; a 16-bit or HDR master mix
- Developer ID signing, notarization and a pre-macOS-26 FFmpeg build (`--portable` bundles Homebrew FFmpeg)
- Editing the show graph beyond deck patches, Score view and Spatial view
