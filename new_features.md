# New Features: Make VIRTUAL an Exceptional Video Editor and EFX Mixer

## Purpose

This document proposes new capabilities for VIRTUAL, based on a review of the
current application. The source tree already has a strong four-deck live mixer,
HAP and FFmpeg playback, GPU effects, audio/MIDI/OSC control, camera capture,
projection mapping, NDI output, clip envelopes, timeline editing, journaling,
and project recovery. The next work should reduce show risk and add missing
creative workflows instead of expanding the effect catalogue indiscriminately.

The recommendations are ordered around five outcomes:

1. Make prepared shows faster and safer to build.
2. Make live mixing, cueing, and automation feel predictable.
3. Make the timeline and mixer operate as one production system.
4. Add professional media, stage, and delivery integrations.
5. Preserve real-time performance and deterministic recovery.

## Current Platform Foundation to Preserve

Any new feature should reuse VIRTUAL's existing capabilities:

- Four decks and 32 persistent clip slots
- Direct HAP and FFmpeg fallback playback
- Four-deck linear-light composition and 35 blend modes
- Deck/master effects, effect packages, LFOs, and clip envelopes
- Live audio, MIDI, OSC, Link, and beat-clock control
- Program preview, clean output, projection mapping, and NDI
- Frame-accurate timeline sequence editing and offline movie export
- Atomic projects, recovery, deterministic replay, takes, and journals
- Show Mode and the fixed emergency control rail

New features should remain accessible to mouse, keyboard, MIDI, OSC, and
automation where appropriate. Show Mode should continue to hide or lock setup
and destructive operations rather than requiring a separate performance
application.

## P0: High-Impact Production and Safety Features

### 1. Unified Clip, Timeline, and Live Mixer State

Add a single edit/perform model instead of treating timeline ownership and live
deck ownership as separate mental models.

Needed capabilities:

- Explicit "Follow Live", "Timeline", "Deck", and "Preview" modes
- Clear visual ownership when the Edit workspace is arming live decks
- Per-deck transfer of timeline selections into live clip slots
- Snapshots of complete output and deck states
- Bidirectional "go to live" and "edit this clip" actions
- Preview of the next cue, clip, or timeline range without changing program
- Atomic commit/rollback for live patches and timeline edits

Acceptance criteria:

- A live operator can identify every deck's source, timeline owner, and next
  change before it occurs.
- Switching from Perform to Edit does not silently alter program state.
- An edit or live action can be cancelled without leaving partial device,
  transport, or GPU state.

### 2. Cue Lists, Cues, and Go/Next/Previous Playback

Build the cue system around named show events, not raw clip launches.

Needed capabilities:

- Cue list with cue number, name, category, target, duration, and notes
- Go, Next, Previous, Hold, Resume, and Cancel operations
- Immediate, beat/bar, timeline, and timecode trigger modes
- Cue groups and nested cue sequences
- Pre-roll, fade, crossfade, and post-action definitions
- Cue rehearsal preview on an isolated monitor
- Large high-contrast cue view for Show Mode
- MIDI, OSC, Link, keyboard, and optional physical controller mappings
- Per-cue preflight and unresolved-media warnings

Acceptance criteria:

- Starting, stopping, or skipping a cue cannot bypass quantization rules.
- A cue can be rehearsed without changing the program output.
- Every cue action is journaled and replayable deterministically.

### 3. Snapshot, Recall, and State Morphing

Turn the existing mixer state and control destinations into reusable presets.

Snapshot scope should include:

- Deck source, transport, levels, bus, transform, crop, and blend mode
- Built-in and package effect parameters
- Master effects and master opacity
- Crossfader and pinned deck
- LFO, audio mapping, and automation state
- Output mapping and blackout state

Needed controls:

- Partial snapshots and include/exclude masks
- Snapshot folders and naming
- Global, cue-linked, and MIDI/OSC recall
- Crossfade between snapshots over milliseconds or beats/bars
- Linear and smooth state interpolation
- Parameter protection and "flash" momentary recall
- Snapshot diff preview before recall
- Conflicting-control warnings for MIDI soft takeover

Acceptance criteria:

- Recall is frame-safe and does not change hidden structural state.
- A snapshot can be previewed without altering live output.
- Playback is deterministic from the same snapshot and show clock.

### 4. Complete Timeline Transitions and Clip Effect Racks

The timeline already supports 16 video tracks, 16 audio tracks, trims, rolls,
slips, slides, ripple edits, markers, speed, and audio gain/fades. Add the
missing transition and effect layers that turn it into a polished editor.

Needed capabilities:

- Transition tracks or clip-edge transition handles
- Cross dissolve, dip, wipe, push, zoom, Luma, DVE, and shader transitions
- Named transition presets with duration and easing
- Per-clip transform, crop, grade, key, blur, and effect rack
- Timeline keyframes for clip and track parameters
- Master keyframe and EFX bus tracks
- Nested/grouped tracks
- Track compositing modes and track opacity
- Adjustment clips that apply effects to every lower track
- Ripple-safe keyframe adjustment

Acceptance criteria:

- Edges and transitions remain aligned when clips are ripple-edited.
- In/out and keyframe data migrate safely through project versions.
- Frame export uses the same transition/effect implementation as preview.

### 5. Advanced Media Browser and Project Preparation

Replace ad hoc 32-slot management with a robust media preparation system.

Needed capabilities:

- Persistent media pool, bins, smart bins, favorites, and tags
- Search by name, codec, duration, fps, dimensions, health, color, or source
- Runtime proxy/preview state for slow or remote media
- Frame-accurate thumbnail strips and in/out point preview
- Analysis states for loudness, scene cuts, motion, flash, and duplicate frames
- Batch relink, rename, and missing-media resolution
- Media usage view across clips, sequences, snapshots, and takes
- Conflict and storage-health reporting for show folders
- Pack/copy/collect show assets with a portable manifest

Acceptance criteria:

- Offline and relinked projects preserve every clip setting.
- The media browser can distinguish source assets from timeline copies.
- Show packaging reports missing, oversized, or unsupported assets before
  rehearsal.

### 6. Show Preflight and Physical-Device Diagnostics

The existing preflight rail should become a certification workspace.

Needed capabilities:

- Persistent readiness checklist with pass/fail and signed-off state
- Device matrix for cameras, capture cards, MIDI, audio, displays, NDI, and
  external texture sharing
- Display identity, topology, and reconnect simulation
- CPU/GPU latency, thermal, decode, upload, queue, and dropped-frame budgets
- Storage throughput and free-space runway estimates
- Clock drift, Link, OSC, and MIDI beat-clock calibration
- Packet/drop counters and audio/MIDI/OSC latency trends
- One-click rehearsal recording and recovery test
- Machine-readable preflight export for event documentation

Acceptance criteria:

- Any failed required check prevents accidental "show ready" unless explicitly
  overridden.
- A preflight report identifies the exact device, setting, and last-known
  healthy state.
- Certification tests are repeatable on macOS, Windows, and Linux.

## P1: Creative Editing and Performance Features

### 7. Timeline Keyframe Editor for Full Mixer and Output Automation

The clip envelope editor should expand into a full sequence automation panel.

Needed capabilities:

- Lane grouping and value scaling
- Keyframe selection across multiple lanes
- Bezier handles, ease-in/ease-out, step, hold, and overshoot curves
- Copy/paste, reverse, scale, and quantize keyframes
- Audio-band and beat sources for offline automation
- Master, deck, clip, output, and package-effect lanes
- Relative and absolute automation values
- Automation enable, isolate, and conflict priority
- Record automation from live controls
- Time-stretched automation along with clip speed changes

Acceptance criteria:

- Offline sequence rendering and live performance produce the same curve
  interpolation.
- Source, MIDI, OSC, and timeline automation conflicts are explicit.

### 8. Live Pattern, Loop, and Sequencer Engines

Add a performance sequencer for effects and deck launches.

Needed capabilities:

- Step-based deck and scene sequences
- Probability, random rotation, swing, retrigger, and polyrhythm
- Per-step parameter, transform, effect, and blend-mode automation
- Bar-aligned clip launcher scenes
- Scene follow-actions and chainable scenes
- Pattern audition and snapshot-to-pattern conversion
- Independent pattern lanes for cut, mix, effect, and output

Acceptance criteria:

- Sequencer actions share the existing quantized launch queue.
- Patterns remain deterministic with seeds and are journaled.

### 9. Advanced Strobe, Rhythm, and Beat-Analysis Tools

Use the existing beat clock and audio transient data to make musical editing
more automatic.

Needed capabilities:

- BPM/beat-grid detection for imported tracks
- Downbeat and phase correction
- Beat-marker editing and marker-to-transition snapping
- Strobe and flash controls with intensity and duty-cycle limits
- Safety guards for photosensitive or medical-sensitive output
- Tempo-ramp and time-map editing
- Per-clip onset markers

Acceptance criteria:

- Beat-grid changes do not alter source media timestamps.
- Flash frequency and intensity can be constrained for accessibility.

### 10. Audio Production Mixer

The session currently has audio clip gain/fades and a 8-band audio analysis
system. Add a dedicated show and sequence audio mixer.

Needed capabilities:

- Clip and track fader, pan, mute, solo, phase, and metering
- Parametric EQ and compression per track
- Master limiter and loudness measurement
- Audio crossfades with equal-power behavior
- Audio-only export and embed/export with video
- Track buses and sidechain routing
- External I/O device routing
- Offline gain analysis and loudness normalization

Acceptance criteria:

- Audio export uses the sequence's exact frame clock.
- Gain automation and clip fades combine mathematically without clipping.

### 11. Clip Inspector and Storyboard

Add faster asset review and edit decision tools.

Needed capabilities:

- Source/sequence dual viewers
- Shot and scene detection
- Color and waveform/vectorscope inspection
- Source and corrected image comparison
- Clip comments and rehearsal notes
- Rating, color labels, and keyboard review actions
- Marker list with search and navigation
- Storyboard export and cue-sheet view

Acceptance criteria:

- Notes and ratings persist with the project.
- Source and program review never mutate live playback state.

### 12. More Reliable and Discoverable Scripting

Expose existing OSC/MIDI/graph concepts through a controlled automation API.

Needed capabilities:

- OSC method discovery and live route documentation
- OSC bundle recording and playback
- HTTP/WebSocket local control API
- Lua or WASM action packs in an explicit sandbox
- Human-readable macro recipes
- Action validation and dry-run mode
- Time, beat, bar, cue, and MIDI trigger conditions

Acceptance criteria:

- Unsupported actions cannot destabilize the show.
- Automation code is bundled or journaled with the show.
- The API exposes command and state schemas for external panels.

## P1: Graph, Effect, and Shader Workflows

### 13. Visual Typed Graph Editor

The typed graph runtime already has contracts, domains, feedback rules,
budgets, and an immutable compatibility plan. Add an operator-safe editor.

Needed capabilities:

- Node palette grouped by source, transform, effects, compositing, and output
- Port types and value previews
- Parameter-only editing before live commit
- Live shadow graph and frame/beat/bar/timecode commit modes
- Branch preview and bypass
- Node and pass timing meters
- Automatic layout and graph minimap
- Breakpoints and one-frame graph stepping
- Import/export portable graph bundles

Acceptance criteria:

- Invalid graphs never replace the last-known-good plan.
- Graph edits do not exceed declared GPU, memory, or feedback budgets.
- Previewing a graph does not mutate the live GPU state.

### 14. Effect Designer and Shader Publishing

Make the package ecosystem approachable for artists and safer for shows.

Needed capabilities:

- Visual parameter and preset editor
- Built-in node/texturing helpers
- Live compile and diagnostic panel
- ABI conformance and reference-render test
- GPU warm-up and fallback preview
- Signed package metadata and capability declarations
- Package gallery with search, ratings, and local/remote cache
- Deprecation and migration warnings
- Subgraph and reusable macro effects

Acceptance criteria:

- A package declares supported targets and required pass/history resources.
- Shader compilation is generation-safe and preserves the last-known-good package.

### 15. HDR and High-Bit-Depth Pipeline

Add capability-gated HDR without changing standard show behavior.

Needed capabilities:

- 10/12/16-bit and float intermediate options
- HDR container and display metadata
- BT.2020/PQ/HLG color management
- Tone mapping and calibration presets
- HDR-capable capture and output capability detection
- SDR/HDR preview comparison

Acceptance criteria:

- HDR is used only when every required stage and display supports it.
- SDR output remains numerically stable and visually compatible.

## P1: Stage and Hardware Integrations

### 16. External Texture and Video I/O Expansion

Complete the stage I/O matrix.

Needed capabilities:

- Syphon input/output on macOS
- Spout input/output on Windows
- Platform-neutral texture-sharing abstraction
- Low-latency capture from NDI sources
- Blackmagic/DeckLink and similar hardware I/O
- SDI audio embedding/de-embedding
- Genlock and frame-lock status
- Multi-output and multi-GPU routing

Acceptance criteria:

- Optional integrations do not break builds without their SDK.
- Texture sharing and NDI honor output locking and privacy settings.

### 17. Projection and Stage Mapping Enhancements

The existing corner-pin and blackout-mask mapping should become a spatial mapping
tool.

Needed capabilities:

- Soft-edge blends and per-corner feathering
- Bezier quad and mesh warp
- Multiple screen surfaces and zones
- Video input to surface and surface-to-output routing
- Warped canvas and keystone preview
- Content fitting by surface
- Surface calibration and test patterns
- Save/recall mapping snapshots

Acceptance criteria:

- Mapping is independent from the source clip and sequence.
- Every surface survives display reconnect and topology changes.

### 18. Lighting and Stage Control

Add optional stage coordination while keeping video control as the primary
clock owner.

Candidate integrations:

- Art-Net and sACN fixture control
- DMX snapshots and cue crossfades
- MIDI/OSC-to-lighting bridge status
- Generic TCP/serial device actions
- Emergency blackout trigger across supported outputs

Acceptance criteria:

- Stage control failures are visible and do not stop video playback.
- Lighting actions can be disabled without losing cue structure.

## P2: Collaboration and Distribution

### 19. Show Templates and Reusable Presets

Add first-run and in-app starting points.

Examples:

- Four-deck club VJ rig
- Theater/projection cue show
- Streaming/live-camera switcher
- DJ booth with audio-reactive effects
- LED wall stage show
- Offline edit and render template

Each template should include clip banks, output settings, effect looks,
snapshots, MIDI/OSC mappings, preflight, and safe example media.

### 20. Collaborative Project Review

For teams designing shows and edits:

- Comment pins on timeline, clips, cues, and keyframes
- Review mode with read-only playback and frame-accurate comments
- Named work-in-progress branches
- Locked show/cue and media ownership
- Change summaries for project merges
- Portable review bundles
- Optional local network collaboration

### 21. Rendering and Delivery Presets

Expand offline exports:

- H.264, H.265, ProRes, DNx, HAP, and PNG/JPEG sequences
- Alpha-preserving codecs and transparent master exports
- Lossless, mezzanine, social, streaming, and stage-specific presets
- Region, track, and cue render ranges
- Render queue with retry and per-render logs
- Separate audio stems and frame-accurate metadata
- Watermarked review exports
- Background rendering and machine sleep policy

## P2: Usability and Accessibility

### 22. Configurable Workspaces and Keyboard Maps

The app has many commands, but shortcuts and layouts should become configurable.

Needed capabilities:

- Editable command palette
- Per-workspace shortcut profiles
- Numeric keypad and broadcast-style key layouts
- Configurable deck and clip grid geometry
- Operator, editor, programmer, and accessibility presets
- Large targets and high-contrast mode
- Full keyboard navigation for dialogs and editors
- Key display for training and support
- Reversible shortcut conflicts

### 23. On-Screen Learning and Troubleshooting

- First-launch setup wizard
- Guided show-preflight walkthrough
- Contextual action explanations
- Interactive MIDI and OSC route test
- Built-in effect and graph examples
- Recent performance and issue reports
- Exportable support bundle with secrets redacted

## P2: Reliability and Quality Gates

These features are not as visually exciting as new effects, but are necessary
for VIRTUAL to be dependable in a show.

### 24. Frame-Time and Decode Diagnostics

Add a first-class diagnostics timeline:

- Decode, GPU upload, effect pass, composite, present, and readback timing
- Per-deck queue occupancy and frame-age histograms
- P95/P99 frame time, not only average FPS
- Thermal and clock throttling events
- Memory, texture, and decoder allocation history
- Drop/repeat/late/seek/reopen event markers
- Exportable session reports

### 25. Continuous Fault and Recovery Testing

- Fault injection for camera loss, display removal, decode failure, and disk
  write failure
- Reconnect stress tests for MIDI and audio devices
- Project corruption and interrupted-save tests
- Long-duration HAP and FFmpeg soak runs
- 4K/UHD and mixed-frame-rate stress fixtures
- Shader compile/rollback/reload fixtures
- Deterministic replay verification against golden frames

### 26. Portable Project and Archive Format

Complete the portable show bundle:

- Canonical relative media manifest
- Asset checksums and dependency graph
- Automatic proxy/link metadata
- Sequence, graph, snapshots, cues, and controller mapping copies
- Machine-neutral display/output descriptors
- Read-only archive and signed show package
- Migration report for older project versions

## Suggested Delivery Sequence

### Phase A: Safe Prepared Performance

1. Cue lists and high-contrast cue view
2. Complete snapshots and partial recall
3. Unified timeline/live ownership rules
4. Show preflight with a signed-off checklist
5. Portable show pack and asset verification

### Phase B: Professional Editing

1. Timeline transitions and clip effect racks
2. Full timeline keyframe lanes
3. Audio mixer and stems
4. Advanced media browser and proxies
5. Proxy and offline/online review workflow

### Phase C: Live Sequencing

1. Live pattern/step sequencer
2. Beat-grid and onset analysis
3. Snapshot morphing and scene follow-actions
4. Macro/HTTP/WebSocket automation
5. OSC discovery and route recording

### Phase D: Spatial and External Stage

1. Mesh/soft-edge projection mapping
2. Syphon and Spout
3. NDI/SDI/hardware I/O expansion
4. Art-Net/sACN optional control
5. Multi-output and HDR routing

### Phase E: Graph and Shader Power

1. Visual typed graph editor
2. Graph commit previews and pass timing
3. Effect designer and package gallery
4. Subgraphs and macro effects
5. Capability-gated HDR pipeline

## Feature Selection Principles

Every proposed feature should meet most of these requirements:

- It works in both keyboard/mouse and show-control workflows.
- It can be disabled or locked in Show Mode.
- It provides preview, preflight, or rollback before affecting program output.
- It records enough state to support deterministic replay.
- It degrades safely to a last-known-good or neutral state.
- It has bounded CPU, memory, queue, and GPU resource costs.
- It has focused tests and release certification on real devices.
- It solves a missing real-world operator or editor workflow.

## Highest-Value Starting Point

The best next milestone is a complete **Prepared Show** experience:

1. Build and package a show from the media browser.
2. Create a cue list and snapshots.
3. Edit timeline transitions and clip effects.
4. Preview cues and automation off-program.
5. Run preflight across all connected devices.
6. Perform with cue/next/previous, snapshot recall, and Show Mode.
7. Export, recover, and replay the show deterministically.

This milestone would make VIRTUAL feel complete as both a live EFX mixer and a
professional video production tool, while using the existing media, graph,
performance, and safety architecture rather than creating competing systems.
