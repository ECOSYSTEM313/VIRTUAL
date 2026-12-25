# VIRTUAL operator guide

The editor opens in **Performance**. Use **Audio** for audio analysis and
mapping, or **Setup / Connections** for project, device, output and OSC setup.
These views are session-only. Show Mode returns to Performance. Master opacity,
blackout, freeze and the A/B crossfader remain above the scrolling editor in
every view. See [AudVis bridge and operator workspaces](AUDVIS_BRIDGE.md) for
connecting Blender's VIRTUAL Bridge panel.

## Session journal

Every app run records its supported performance commands under
`.virtual/session/` in the current workspace. The operator header reports
journaled command and checkpoint counts, queue overruns and persistence errors.

Journal writing is bounded and asynchronous. If storage stalls or fails,
program output continues and the in-memory performance take remains active.
The runtime creates an atomically replaced recovery checkpoint every 600
rendered frames.

Open **Session recovery**, select **Scan journals**, choose a prior take and
select **Restore take**. The active journal is never offered as a recovery
candidate. The panel reports checkpoints and safely ignored torn tails. Load
the matching `.virtual` project first so recovered clip launches resolve to the
same media slots. Restore applies mixer, transport, output, effect, LFO and
modulation state, then continues recording in a fresh journal.

Version-six projects carry a stable project identity and a bounded catalog of
take names, IDs, journal filenames and creation times. The recovery scan hides
journals linked to another project and labels older journals as unlinked.
Enter a printable name before **Start named take** or **Restore as named
branch**. Scoped deterministic seeds can be edited in the same panel. Seeds
and the active typed graph are saved with the project.

Use the timeline slider to select an earlier show time, then choose **Restore
cursor as branch**. Replay starts from the closest preceding checkpoint.
Enter a label and choose **Add marker** while recording; after scanning that
journal, marker buttons position the replay cursor at their exact show times.
Project take metadata can be renamed or removed; removal only unlinks the
catalog entry and deliberately leaves the journal file on disk.

Choose **Export copy** to copy the selected take into the displayed export
directory (relative paths resolve from the workspace), or **Archive copy** to
copy it under `.virtual/archive`. Each operation creates a new unique folder
with the journal and its checkpoint when present. Existing exports and source
session files are never overwritten, moved or removed.

MIDI mappings, performance keyboard shortcuts and continuous mixer/effect/LFO
controls use the same command gateway. Their origin is retained in the journal,
so a replay can distinguish an operator gesture from a specific MIDI device or
keyboard emergency command.

Open **OSC input**, enter a UDP bind address and choose **Listen** to accept
remote mixer, deck, clip, scene, tempo and output commands. Use loopback
(`127.0.0.1:9000`) unless the show-control network should reach the app. OSC
sender addresses are retained as journal origins, and malformed/overflow
counters are visible beside the listener status. The complete route table is
in [OSC.md](OSC.md).

Set **Feedback target** and choose **Send feedback** to transmit an immediate
state snapshot followed by accepted control changes. Future OSC bundle
timetags execute on the first frame at or after their NTP deadline; pending
and rejected scheduled-message counts are visible in the same panel.

Deck transforms, crop/source/blend choices, effect-slot order, LFO and
modulation routing, master effects/modulation, and accepted media assignments
are also journaled as stable field commands. Project opening establishes a new
baseline and is not recorded as live performance traffic.

VIRTUAL is a four-deck live video mixer. Each deck can play a clip or receive a
live camera/capture-card feed, run its own effects and modulation, and feed the
A/B crossfader.

## Start the application

```sh
cargo run -p virtual-app
cargo run -p virtual-app -- clip-a.mov clip-b.mp4
cargo run -p virtual-app -- performance.virtual
```

For performance testing, use a release build:

```sh
cargo run --release -p virtual-app
```

## Preflight and Show Mode

The window is one top bar, one workspace and one status bar. The top bar holds
the **File** menu, the workspace tabs (**Perform**, **Edit**, **Cues**,
**Nodes**, **Audio**, **Setup**), tempo and quantize, **MIDI**, **Theme**, **Show mode**, **Freeze**
and **BLACKOUT**. In every workspace except Edit, the **Program** panel on the
right keeps the live picture, crossfader, master, layers and output buttons in
reach. Drag its edge to resize it. **Scopes** above the picture opens the
[measuring window](#color-studio-and-scopes).

The left end of the status bar summarizes output health, missing or
still-loading media, requested MIDI devices that have not connected, a
requested audio input that is disconnected, rejected master or deck effect
reloads and effect-registry errors, unsaved project changes, and saves that
are still pending or have failed. **Ready for show** means every one of these
is clear; audio, MIDI and OSC remain optional unless the project actually uses
them. The right end shows connection lamps and the frame rate.

Click the summary to open the **Show check**, which lists every check with its
result; hover a result for the exact clip, device or file.

- **Accept** goes on with a failed check as it is, so it no longer counts
  against **Ready for show**. If the trouble clears and comes back, it has to be
  accepted again. Accepting is never saved.
- **Signed off by hand** is the crew's own checklist. **Add the usual ones**
  starts it off. Unsigned lines count against **Ready for show**. The list and
  its signatures are saved with the show; **Clear signatures** opens every line
  again for the next night.
- **Save report…** writes the results to a JSON file.

The check informs; it does not stop you from entering Show Mode.

Both bars stay on screen however far a workspace is scrolled. Conditions that
change what the controls do (a failed save, a frozen program, a timeline
driving the decks, MIDI or audio mapping) appear on a strip under the top bar.
A save failure stays there until the same file saves successfully or you press
**Dismiss**.

Press **Open window** in the Program panel's Output card to reopen the external program window
after closing it, restore it if minimized, or bring it forward. This button
also remains available in Show Mode.

Use **Lock** beside it to prevent closing or disabling the output
during a performance. **Unlock** releases the lock. While locked,
window close requests (including closing the operator window), the `O` toggle,
and setup or OSC output-disable requests are blocked. Both buttons remain
available in Show Mode. The lock starts off each time the app launches.

After setup and saving, press **Show mode** in the top bar. Show Mode keeps
clip and scene launches, deck transport, levels, solo/bypass, live per-deck
effect sliders, compact master-effect bypass/wet cards, the A/B crossfader,
master opacity, freeze and emergency blackout available. Custom cards keep the
selected algorithmic package name visible. It hides or locks
output/project/device setup, file drops, slot movement, relink/clear, eject,
MIDI mapping, audio device selection and audio mappings, opening or
recovering another show, Save As, bus/blend structure, transforms,
effect-chain reordering and resets, modulation, package selection and advanced
master-effect editing. Audio meters and response controls stay live, and so do
video-input switching and camera recording, which are performance controls.
**Save** (`Cmd/Ctrl+S`) and autosave keep working. The lock is enforced by the
application, not only by hiding controls. Press **Show mode** again to return
to preparation.
The lock is deliberately temporary and is not stored in a project.

Master freeze intentionally holds the exact final program frame. While it is
active, deck FX, deletion and source changes are accepted but cannot appear on
program output until freeze is released. A warning appears under the top
bar whenever this hold is active.

**Perform** shows the clip grid with an inspector below it. Each deck row starts
with the deck's select button, bus **A**/**B**, mute (**M**), solo (**S**) and
level, so all four decks can be mixed without opening an editor. Click a deck
letter, or any slot in its row, to point the inspector at that deck. Its tabs
are **Deck** (source, transport, transform), **Clip & source** (trim, launch,
envelopes, cameras, generators), **Effects**, **Modulation** and **Master FX**.
Turn on **All decks** to show the current tab for all four decks at once;
**Theme → Deck layout** chooses how they are arranged.

FFmpeg and its development libraries must be installed. HAP uses the direct
GPU-compressed path; other supported movies and stills use FFmpeg.

## Load and trigger clips

1. Drag a MOV, MP4, MKV, AVI, WebM, MXF, PNG or JPEG file from the desktop
   onto the clip slot you want, for example deck C slot 2. That slot and deck
   become selected and the clip loads there. Dropping several files together
   fills the following slots of the same deck. Dropping onto a deck strip loads
   that deck's selected slot; dropping anywhere else uses the selected deck and
   slot, as before.
2. Wait for the slot to show its thumbnail and filled-circle first-frame
   readiness marker.
3. Click the slot to launch it.

To reorganize a bank, drag any populated or missing-media slot onto another
slot. An empty destination receives the clip; an occupied destination swaps
the two clips so media is never overwritten. Playback settings and previews
follow their clips. Slots with an active import or restore cannot move until
that background operation finishes.

The selected slot is shown directly below the grid with a **Delete selected
clip** button. `Delete` or `Backspace` performs the same action when a text
field is not consuming the key. Deletion clears pending slot work, queued
launches and cached previews through the same journaled path. Deleting the
currently playing slot also stops its decoder, clears its uploaded GPU texture
and empties that deck's live signal. Show Mode blocks clip deletion.

To populate multiple slots, drag a folder onto the starting slot (or select
the starting slot and drop the folder anywhere else in the window). VIRTUAL recursively finds supported media, sorts paths
lexically, fills from the selected slot, wraps across decks and skips occupied
slots. At most the 32 available clip addresses are assigned. The status line
reports scanning, probe progress, truncation caused by available capacity and
completion.

Folder scanning accepts MOV, MP4, M4V, MKV, AVI, WebM, MXF, PNG, JPG and JPEG.
It is bounded to 16 directory levels and 4,096 entries per directory. Files
that fail probing remain visible in their assigned slot with an error while
the rest continue importing.

Scene buttons and number keys `1`–`8` launch the same slot across all four
decks. Choose Immediate, Next beat or Next bar before triggering.

A green dot marks the clip playing on its deck. Hover a slot to see whether its
first-frame launch preview is ready; **Setup → Diagnostics** shows the total
out of 32. On a ready launch, this preview
appears immediately and is replaced by the full-resolution decoder output.

Each active deck exposes level, A/B bus assignment, play/pause, restart,
freeze, loop/one-shot, speed and seek controls. Camera decks expose freeze but
disable file-only transport controls.

Expand **Selected clip playback** below the clip grid to configure the selected
slot:

- **Restart at In** always launches from the trim start.
- **Resume last position** remembers where that slot was when another source
  replaced it; reaching the end causes the next resume to start at In.
- **In** and optional **Out** are source-time seconds.
- **BPM-relative duration** limits the range to a number of beats from In. The
  effective end uses whichever comes first: Out, media end or beat duration.

The deck playhead, Restart, Loop and One shot controls all respect this
effective range. Changing BPM immediately changes a beat-relative boundary.

Conventional-codec slots show their indexed keyframe count in the deck
metadata and clip tooltip. A `capped` marker means the clip reached the
65,536-entry safety limit; seeking still works, but targets after the indexed
region may require a longer forward decode from the last indexed anchor. HAP
clips use their direct compressed path and do not report a conventional
keyframe index.

The performance line includes **RGBA pool** diagnostics:

- **alloc** counts new pixel buffers or capacity growth.
- **reuse** counts frames served by returned storage.
- **live** is the number of leases still held by decode/scheduling/render.
- **discard** counts non-blocking returns dropped because the bounded pool was
  full or gone.
- **MiB** is cumulative allocated pixel capacity, not current resident memory.

During stable-resolution playback, `alloc` should flatten while `reuse`
continues increasing. Growth after a resolution switch is expected; continuous
growth at a fixed resolution should be treated as a soak-test failure.

## Decoder failure rehearsal and soak

The normal workspace tests include an injected mid-stream decoder failure,
recovery on a new generation, 100,000 frame-buffer reuse cycles, 10,000
generation changes and 64 FFmpeg reopen cycles. Before a release candidate,
run the extended 10,000-reopen decoder soak:

```sh
cargo test -p virtual-media --test hap_mov_demux \
  extended_decoder_reopen_soak -- --ignored --exact
```

The test fails if fixed-resolution RGBA allocation grows beyond the decoder's
bounded working set, a generation is mislabeled, a reopen fails or a frame
lease remains live after the source ends. This complements, but does not
replace, a show-machine soak with the actual media, capture devices and output
displays.

## Connect a camera or capture card

1. Select the destination deck and an empty clip slot.
2. Choose an AVFoundation device in the **Deck input** strip below the clip
   grid.
3. Set the requested width, height and frame rate.
4. Click **Video**. The same controls remain available in Show Mode.
5. Click **Record clip**, then **Stop**. VIRTUAL finalizes the movie in the
   workspace `recordings` directory and installs it in the selected slot after
   probing and thumbnail generation complete.

Use **Refresh** after attaching hardware. A manual AVFoundation device ID such
as `0` can be entered when discovery does not return a label. macOS may require
camera permission for VIRTUAL or Terminal. HDMI capture cards that appear as
AVFoundation video devices use the same path.

Live capture and recording use bounded queues. If rendering or storage stalls,
stale frames are dropped to keep latency from growing; the Deck input strip
reports recording drops. Recordings use uncompressed RGBA MOV for predictable,
encoder-free capture, so allow roughly 6.6 GB per minute at 720p30 or 14.9 GB
per minute at 1080p30. Short capture loops are the intended first workflow;
compressed recording is a planned upgrade.

## Generators

A deck can draw its own picture instead of playing a clip. Load one from the
deck's source list; its window opens by itself. Start with a picture under
**Looks**, press **Surprise me** for something new or **Mutate** for a variation,
and **Back** if you liked the last one better. **Keep this look** saves it with
the project for any deck and for cues.

The patterns on the **Sound** tab need a connected audio input. See
[Generators](GENERATORS.md) for every pattern and control.

## Effects

Every deck has three groups of built-in effects, then one slot for an effect
package, before its layer is blended. The two master slots run packages on the
finished mix. See [Effect packages](EFFECT_PACKAGES.md) for what is supplied.

Open **GPU effects** on a deck. Available controls include:

- Hue, contrast, saturation, black level, white level and gamma
- Bit reduction and black-light inversion
- Mirror, neon glow, fractal fold, jitter and find edges
- Three more fold algorithms beside fractal fold, each with its own amount
  that can be stacked, MIDI-learned and LFO/audio-modulated:
  - **Spiral fold** twists the kaleidoscope seams with distance from the
    centre and drifts slowly, so wedges spiral inward.
  - **Kali fold** is a recursive Kaliset inversion fold (`|p| / p·p − c`);
    the amount deepens the recursion smoothly, from soft warps to dense
    fractal detail.
  - **Koch fold** mirrors the image into a snowflake sixth and recursively
    reflects it along Koch-curve edges, tiling it into crystalline cells.
- Pixelate, luma key, bloom threshold/radius and chromatic bloom spread

The chain has three rows: **Geometry**, **Color + levels**, and **Stylize +
key**. Use the arrow buttons to reorder them. Every row has an independent
**Bypass** and **wet** control; zero wet returns that stage to its dry input
without changing its parameter knobs. Geometry remains the bounded UV prepass;
Color and Stylize follow their relative displayed order. **Load preset** offers
Neutral, Neon night, Blacklight, Glitch and Halation. **Reset chain** or
**Reset effects** restores neutral parameters, full wet, no bypass and the
legacy-compatible Geometry → Color → Stylize order.

**Adjustment layer.** Tick this at the top of a deck's **Deck** tab and the deck
stops showing its own source. Its effects then work on the picture of the layers
beneath it. The deck's level sets how much of the treatment shows. Use it to
grade or blur several decks at once, and leave the decks above it alone.

### Color Studio and scopes

**Color Studio** grades a deck, a master slot, or the layers beneath an
adjustment layer.

- **Basics** hold exposure, white balance, contrast, saturation, shadows and
  highlights. **Vibrance** raises weak colors more than strong ones.
- The three wheels color the shadows (**Lift**), the middle (**Gamma**) and the
  highlights (**Gain**). Drag inside a wheel to push the color that way, hold
  `Shift` for fine moves and double-click to center it. The slider beside it
  sets the brightness.
- **Lookup table** takes a `.cube` file from a grading program or camera maker.
  It is applied after everything else. **LUT amount** blends it in.
- A file that is missing or cannot be read is listed in the Show check under
  **Effect files**. The effect runs without it.

**Scopes** measure the picture: **Waveform** (brightness across the frame),
**Parade** (red, green and blue side by side), **Vectorscope** (hue and
saturation, with a line for skin tones) and **Histogram**. The window also gives
the share of the picture that is clipped or fully black. It measures Program, or
the timeline preview while the Edit workspace shows one, and says which.

Decks are worked on in 16 bits per channel. The finished mix is 8-bit, so for a
strong grade of the whole picture use an adjustment layer on the top deck rather
than a master slot; it shows less banding.

Effects run on each source before deck composition. Slot order, bypass and wet
mix are saved in the project. Existing projects that predate effect slots open
with the legacy-compatible default order.

### Master effects and blur

Expand **Master effects** below the crossfader and master controls. Two
reorderable slots can be Empty, Separable blur, Feedback / trails or Custom
package. Blur exposes a 0–32 pixel radius. Feedback exposes 0–0.99 persistence;
larger values retain more of the previous final frame. Every kind uses the
common bypass and wet controls. The arrow buttons change master evaluation
order, and **Reset master effects** returns both slots to Empty.

With both slots empty or bypassed, composition renders directly to program
output. Enabling blur or feedback activates fixed ping-pong/history targets
allocated at the chosen composition resolution; no effect texture is created
during a frame. The program target also reserves one custom history texture per
master slot. UHD uses about 189.8 MiB of additional bounded texture storage
versus the direct path, so certify the target GPU at show resolution.

Feedback history resets on a source launch/change, active source removal,
project load, composition resize, blackout, or after feedback is disabled.
The first frame after reset is clean and seeds new history. Master freeze holds
the exact final frame and pauses history evolution; blackout still takes
priority and clears the future history state.

The **Effect package** field points to a versioned JSON manifest. The bundled
processor is resolved from trusted development, executable-adjacent or macOS
bundle resources rather than from the process launch directory. Choose
**Watch** after changing the path; the app checks the manifest and referenced
WGSL every 500 ms.
**Reload now** requests an immediate compile even when the files appear
unchanged. Successful reloads show the package name and fingerprint. Rejected
schema, WGSL or GPU pipeline changes are shown in amber and the last working
pipeline remains on program output.

Package shader paths must be relative to the manifest and cannot traverse out
of their directory. A replacement `master_processor` package must retain the
documented master-v1 bindings and declared vertex/fragment entry points.

Packages targeting the master runtime in an immediate subdirectory of any
effect resource root appear when a master slot is set to **Custom package**.
That includes manifest-v1 role `master_effect` and manifest-v2 role `effect`
with target `master` and ABI `master-v1`. Bundled resources are found from the
development workspace, beside a release binary, or in a macOS bundle without
depending on its launch directory. An existing `effects` directory in the
active show workspace is also scanned. User packages can live in
`~/Library/Application Support/VIRTUAL/effects`; additional roots come from
the platform-separated `VIRTUAL_EFFECT_PATH` environment variable.
Select a package and its manifest controls are created automatically.
**Refresh registry** performs one synchronous rescan after adding or removing
a package, then hands registered replacements to the reload worker without
discarding the last working pipelines while they compile. Very large custom
package roots can therefore cause a brief control-side pause until the planned
asynchronous registry scan lands. Parameter
values and package IDs were introduced in project version 3 and remain part of
the current version-5 schema. If a saved package has never loaded, that slot
passes its input through unchanged. The package panel reports whether the
selected effect uses one or two bounded render passes.

Expand **Master modulation matrix** for three free-running or tempo-synced LFOs
and eight routes. A route can use a master LFO, RMS, bass, mid, high, transient,
beat phase or bar phase, then target any parameter in either active custom
slot. Amount is bipolar; negative values invert the source. Targets use stable
package/parameter identity, so reordering controls in a manifest does not
redirect saved routes.

Each generated custom parameter also has **MIDI learn** and **Clear** buttons.
Connect a controller, click Learn and move the desired hardware control.
Custom ranges outside 0–1 can be adjusted in the MIDI mapping table's output
range fields.

**Chromatic Split** is the bundled one-pass example. **Spectral Echo** is the
two-pass example: its first pass produces an intermediate in the fixed scratch
texture and its second pass combines that intermediate into the slot output.
**Temporal Melt** demonstrates the optional previous-slot-output history.
Its first frame after selection or reset is clean; subsequent frames sample the
saved slot output. The custom package panel identifies temporal packages.

The bundled algorithmic set also includes **Recursive 2D Lab** (mirror IFS,
Julia and Möbius-like image recursion), **Fractal Volume 3D** (box nebula,
kaleidoscopic tunnel and orbit-bulb fields), and **Hyper Recursion 4D+**
(tesseract, quaternion and Clifford-style 4D–6D projections). Choose Custom
package, select one of these names, then start from its three supplied looks or
shape the grouped function, transform, motion and finish controls directly.
These three packages are available in both master Custom slots and each deck's
**Algorithmic package** selector. Deck placement runs after that deck's
built-in effects and before its selected layer blend.

## Key a green screen

1. Put the background on one deck and the subject on a deck above it.
2. On the subject's deck, open **Effects** and choose **Keying Studio**.
3. Press **Green screen** or **Blue screen**, then **Find screen color**. It reads
   the color from the picture's edges, whether or not the deck is on air.
4. Set **View** to **Key matte**. The subject should be white and the screen
   black. Raise **Tolerance** until the screen is black, then **Softness** for the
   edge. **Clear screen** and **Fill subject** remove what is left.
5. Set **View** back to **Result**. Press **Hair and fine edges** or **Tight edge**
   to try another edge with the same color.
6. If the frame shows the studio, set **Keep only** to a rectangle around the
   subject. If part of the subject disappears, cover it with **Never key**.
7. To seat the subject in the scene, raise **Light wrap**. Light from the decks
   beneath then spills over the subject's edge; **Wrap width** sets how far. It
   needs a visible deck beneath and does nothing in a master slot.

### Key without a screen

With a camera that does not move, a still of the empty shot can replace the
screen.

1. Choose **Keying Studio** and press **Clean plate**.
2. Clear the subject out of the shot and press **Take clean plate**. VIRTUAL
   averages 16 frames of the deck into a picture in the workspace's `plates`
   folder. You can also choose a picture of your own.
3. Bring the subject back. Everything that differs from the plate is kept.
   Raise **Tolerance** if the background flickers through, and **Ignore
   shadows** if the subject's shadow is kept.

Take a new plate whenever the camera, its exposure or the lighting changes. A
subject with the same color as the wall behind it cannot be separated this way.

A view other than Result also appears on Program. The deck's panel, the status
bar and the Show check say so until you change it back.

## Nodes

A deck normally runs one effect package. In the **Nodes** workspace you wire
several together, with masks, blends and the layers beneath, into one treatment
of that deck.

1. Choose the deck. A dot marks the decks that already run a patch. **Start
   from** keeps the deck's current effect as the first node; **Templates** offers
   five patches to start from.
2. Add a node with **Add node**, or right-click the canvas to put it where you
   click. A node added while another is selected goes behind it.
3. Drag from an output to an input to wire them. Right-click a node to remove or
   duplicate it or to cut its wires.
4. Select a node to see its picture and its settings on the right. The settings
   have the same looks, files and MIDI learn as in the **Effects** tab.

| Node | What it does |
|---|---|
| Picture | What the deck plays, after its transform and built-in effects |
| Layers below | What the audience sees of the decks under this one |
| Blend | Lays one picture over another, with any blend mode |
| Mask | Cuts a picture out with the brightness, opacity or one color of another |
| Transform, Soften, Color | Move, blur or tint a picture |
| Gradient, Noise, Shape | Draw a picture, mostly for use as a mask |
| Effects | Every deck effect, each with its own **Mix** |

- `Cmd/Ctrl+Z` undoes a wiring change and `Cmd/Ctrl+Shift+Z` repeats it.
  `Delete` removes the selected node and joins its wires. **Show all** fits
  the patch into view.
- Click an empty part of the canvas for **Bypass** and **Wet** of the whole patch.
- A patch holds up to 32 nodes. A wire that would feed a node its own result is
  refused.
- To run a patch, choose **Node patch** among the deck's effects. Choosing
  another effect there puts the patch aside, and **Bring back this deck's last
  patch** restores it until you close VIRTUAL.
- Each node is one more pass on the graphics card. Watch the frame time, and
  rehearse large patches at the show's output size.
- Patches are saved with the show. Wiring is locked in Show Mode.

## Layer transforms

Open **Layer transform** on a deck to adjust:

- Horizontal and vertical position in normalized output coordinates
- Uniform scale from 0.05× through 4×
- Rotation from -360° through 360°
- Independent horizontal and vertical flips
- Left, right, top and bottom normalized crop
- **Fit** to preserve the full image with transparent bars
- **Fill** to preserve aspect while centrally cropping to cover the layer
- **Stretch** to map the cropped source directly to the layer

Pixels moved outside the layer bounds become transparent instead of smearing
the source edge. **Reset transform** restores centered, unscaled, unrotated
and uncropped Stretch geometry. Transform settings are stored per deck in the
project.

## Blend modes

Choose a blend mode beside each deck's Bus A/Bus B assignment:

The picker exposes 35 modes across Standard, Contrast, Component and VIRTUAL
families. Familiar examples include:

- Normal
- Add
- Screen
- Multiply
- Difference
- Lighten
- Darken
- Overlay

The mode controls how that deck combines with layers already accumulated
inside its assigned bus. Blending is calculated in linear light with
alpha-correct source-over coverage. The selected mode is stored in the project;
older projects load as Normal.

## Solo and bypass

Use **Solo** to isolate a deck without changing any other deck settings.
Multiple soloed decks remain active together, including decks assigned to
different buses. When any Solo is active, non-solo decks are excluded before
bus composition.

Use **Bypass** to remove a deck from composition while preserving its level,
bus, transform, blend mode and effects. Bypass takes precedence over Solo.
These controls are stored in the project; older projects load with every deck
active and unsoloed.

## LFOs and modulation matrix

Open **LFOs + Mod Matrix** on a deck.

Each deck has three LFO sources. An LFO can run in Hz or synchronize to the
internal beat clock at 1/16 to 8 beats per cycle, including triplet and dotted
divisions. Waveforms are sine, triangle, saw up, saw down, square, sample & hold
and smooth random. **Unipolar** keeps the output between 0 and 1, **Invert**
flips it, and **Offset** shifts the whole wave.

Enable **Direct** for a simple one-source/one-destination assignment. Disable
Direct to use the LFO only as a matrix source.

The matrix has eight routes per deck:

- Choose LFO 1–3, Audio RMS, bass, mid, high, transient, beat phase, bar
  phase or any of the eight spectrum bands as the source.
- Choose any continuous effect parameter as the destination.
- Set an amount from `-1.0` to `+1.0`.
- Negative amounts invert the modulation.
- Multiple routes can share a source or destination and are summed safely.

## Clip envelopes

An envelope is a curve over a clip's own length that moves a control while the
clip plays: fade a deck in over the first half, or gate the crossfader in eight
steps. It follows trims, speed and loops, because its start and end are the
clip's In and Out points.

1. Select a clip and open **Clip & source**.
2. In **Clip envelopes**, choose a control under **Add envelope**. A clip can
   drive its own deck, the crossfader and master opacity, up to eight controls.
3. Click the curve to add a point, drag to move it, right-click to remove it.
   With a point selected, set its exact value and how it reaches the next point:
   Linear, Smooth, Step or Exponential. **Shape** fills in ramps and gates.

- Envelopes act only while their clip plays. Pause or freeze the deck to take
  the control back; it keeps its last value when the clip ends.
- An audio mapping on the same control wins over the envelope.
- A clip dragged to another deck takes its envelopes along and drives the new
  deck. Loading different media in the slot, or deleting the clip, removes them.
- A clip without a known length holds the curve's first value.
- Envelopes are saved in the project and locked in Show Mode, where they keep
  playing.

## Timeline clip looks and transitions

In the **Edit** workspace, double-click a clip on the timeline, or select it
and open the **Clip** tab next to **Source**. Clicking a linked clip selects
its picture and sound together; the buttons at the top of the tab switch
between them. Pause and release the timeline before editing.

**Fades.** Set *Fade in* and *Fade out* in frames. They fade the picture on a
video track and the sound on an audio track.

**Look.** Opacity, scale, position and rotation are always listed; **Add
effect** adds crops and color, geometry and stylize effects.

- Opacity and scale multiply the deck's own; position, rotation and crop add to
  it; an effect replaces the deck's amount for that effect while the clip is on
  screen. The deck's controls are not changed.
- An effect also shows when its stage is bypassed on the deck. The deck's own
  amounts in that stage stay off.
- To give a look to other clips, copy a clip (`Cmd/Ctrl+C`), select them and
  press `Cmd/Ctrl+Alt+V`.

**Keyframes.** Put the playhead on the clip and click the diamond beside a
setting. From then on, changing it sets a keyframe at the playhead. The arrows
step between keyframes, and +/− adds or removes one. In the curve, click to add
a keyframe, drag to move it and right-click to remove it; select one to choose
how it reaches the next. Click the diamond again to stop animating and keep the
current value. Keyframes stay on their frames through trims and razor cuts, and
spread out or close up when the speed changes.

**Transitions.** `Cmd/Ctrl+D` adds a dissolve where the selected clip starts, or
at the cut nearest the playhead, and removes it when there is one. Choose the
kind and length in the Clip tab. Linked sound cross-fades with its picture.

- A transition is centred on a cut between two touching clips. All kinds but
  **Dip** show both clips at once, so each needs spare source beyond the cut. A
  length that does not fit is shortened, and the status line says so.
- Moving the clips apart removes their transition. Undo restores it.
- **Push** moves both pictures across the frame edge to edge, and **Zoom**
  dives into one and out of the next. The easing menu sets how the picture
  moves through a transition; sound always cross-fades evenly.
- **Live playback:** with **Drive live Program** on, transitions play as they do
  in the preview. VIRTUAL opens the second clip 1.5 seconds ahead of the cut.
  If its file is not ready in time the transition plays as a cut, and the
  status line says when a file could not be read. A Program up to 1440p runs
  transitions on two decks at once, a larger one on one deck; the lower tracks
  cut. Plain cuts between files are read ahead in the same way, so a deck does
  not go black while its decoder starts.

**Adjustment layers.** **Add → Adjustment layer** puts a clip on a free video
track above, over the marked range or the clip at the playhead. It has no picture
of its own: its look, its fades and its deck's effect apply to the decks beneath
it. It needs a track routed to a deck that no other clip uses at that time.

**Nested sequences.** **Add → Sequence** plays another sequence as one clip.
**Nest selection** turns the selected clips into a sequence of their own and
puts that in their place. Double-click the clip to open what is inside; changes
there show wherever it is used.

- The picture and the sound are two linked clips. Remove the sound clip to
  nest the picture alone.
- Sequences can be nested four deep. A sequence cannot contain itself.
- Inside, the clips' own looks and transitions apply. Deck effects and
  transforms do not; the ones of the deck that plays the nested clip treat the
  finished result.
- Live, VIRTUAL draws a nested sequence ahead of the playhead and shows it on
  its clip's deck. Release the timeline to edit what is inside.

**Export…** renders all of this to the movie. A **Timeline…** (OpenTimelineIO)
export carries dissolves; looks, fades, gains and other transitions are stored as
VIRTUAL metadata, and the status line lists what other applications will not
show.

## Cues and snapshots

The **Cues** workspace holds the prepared order of the show. **Go** fires the
next cue; everything a cue does happens together.

**Snapshots** store the mix: levels, buses, blend modes, mutes, motion, effects,
modulation, crossfader, layers and master. They do not store what the decks
play, blackout, freeze, audio mappings or output settings. **Capture** stores
the mix as it stands and **Update** replaces it. The button at the end of the
row chooses which decks and which parts a recall changes. Hover **Recall** to
see what it would change now.

**Record cue** makes a snapshot and a cue that launches the clips now playing
and recalls that mix. A deck that is generating has its look saved in the project
and brought back by the cue. Cameras are not recorded. **Add empty** starts from
nothing. A cue can launch a clip or scene, bring in a saved
[generator look](GENERATORS.md), recall a snapshot, play the timeline from a frame, release it, set
blackout or freeze, and set the tempo.

- **Starts** is when the cue fires after it is called: at once, on the beat or
  on the bar. This is the cue's own setting; the quantize menu in the top bar
  is not applied as well.
- **Fade** is how long its snapshot takes to arrive.
- **Then** calls the next cue by itself, that long after this one fires.
- **Timeline** also fires it when the armed timeline plays through that frame,
  exactly there. The frame belongs to whichever sequence is open.

| Control | Key | What it does |
|---|---|---|
| Go | `Enter` | Fires the next cue. A second press within ¼ second is ignored. While held, resumes instead |
| Next / Previous | `Page Down` / `Page Up` | Moves which cue is next. Nothing fires |
| Hold | | Pauses waits, follows, fades and the armed timeline; again to resume |
| Cancel | | Drops what is waiting, following or fading. What has happened stays |

The keys act where the cue controls are on screen: in this workspace and in Show
Mode. All five controls, and the first 32 snapshots, can be mapped to MIDI and
have [OSC addresses](OSC.md). Double-click a cue to make it the next one.
`Cmd/Ctrl+Z` undoes edits to cues and snapshots.

**During a fade your hands win.** A fader you move leaves the fade and stays
where you put it; so does one moved by a controller, an audio mapping or a clip
envelope. Changing a switch on a deck, such as its mute or an effect slot, takes
that whole deck out of the fade. LFO rates and other switches change at the
start of a fade, not gradually. A mute fades the deck out first.

**Rehearse** runs the list with its real timing without touching Program. It
shows what would have fired but not a picture of it. Show Mode turns it off.

**In Show Mode** a cue strip above the clip grid shows the next cue and its
notes in large type, the last cue fired, and what is waiting or fading.

A cue marked **CHECK** will not work as it stands: an empty or offline clip, a
deleted snapshot, a missing effect, a frame past the end of the timeline, or a
clip launch while an earlier cue has given the decks to the timeline. These
also count in the status bar. A cue that is called anyway does what it can and
says what it could not do.

Every cue and recall is written to the session journal. Long fades leave a point
there every second.

There is no timecode input, so cues cannot follow an external timecode.

## Audio-reactive modulation

In the **Audio** workspace, choose an input (the
built-in microphone or any audio interface) and click **Connect**. On macOS,
grant microphone/audio-input permission if prompted. For a multi-channel
interface, pick one channel or **All channels (mono mix)**; changing the
channel while connected reconnects immediately. The top bar
shows small level meters while an input is connected.

### Waveform and spectrum view

Above the band bars, a fine spectrum curve runs from 20 Hz to 20 kHz on a log
scale with the eight bands shaded behind it and a slowly falling peak-hold
trace. Hover it to read the exact frequency, level and band; click a band's
region to start mapping that band. The readout above it names the loudest
frequency and its band, which is the quickest way to find where a kick, bass
line or hi-hat sits. Below, the waveform shows the last four seconds of input
(red columns are clipping) beside an oscilloscope of the latest ~21 ms.
**Freeze** holds both views for inspection; **Reset peaks** clears the
peak-hold trace.

### 8-band spectrum EQ

The spectrum splits the input into eight bands: Sub 20–60 Hz, Bass 60–150 Hz,
Low mid 150–400 Hz, Mid 400 Hz–1 kHz, Upper mid 1–2.5 kHz, Presence 2.5–5 kHz,
Brilliance 5–10 kHz and Air 10–20 kHz. Each band has a live bar with a falling
peak marker and a gain slider from −24 to +24 dB (double-click resets it).
**Flat EQ** clears the gains; **Music tilt** lifts the quieter upper bands so
every band moves on typical music. **dB** scale maps the chosen range below
full scale onto 0–1 and keeps quiet bands visible; **Linear** follows raw
amplitude with the gain and noise-floor controls.

### Mapping bands to controls

Press **Map** under a band (or under Level or Transient), then click any
highlighted control: map mode switches on while you choose and switches back
off afterwards. The mapping table lists every binding with:

- **Mode**: *Continuous* follows the band across the output range; *Trigger*
  fires once each time the band crosses the threshold (clip and scene launches,
  restart, tap tempo); *Gate* holds the control on while the band is above the
  threshold (blackout, freeze, play). Launch-style controls default to Trigger
  or Gate.
- **Threshold** for Trigger and Gate, drawn as a marker on the band's bar.
- **Band in**: the part of the band's 0–1 range that spans the whole output.
- **Output**: the value range sent to the control.
- **Inv** to invert, a live meter, and ✕ to remove.

The control picker also lists the parameters of the algorithms loaded on each
deck and master slot. Continuous mappings drive their control directly and are
not written to the show journal; triggers and gates are journaled like MIDI.
Mappings, band gains, the scale and the input device and channel are saved
with the project, and the input reconnects on load when it is present.

Analysis controls, under **Input response**, are:

- **Gain**: scales all normalized signals.
- **Noise floor**: suppresses low-level room/device noise.
- **Attack** and **release**: smooth RMS and band envelopes.
- **Transient**: scales positive RMS onsets.
- **Adaptive normalization**: slowly adjusts analysis gain toward the selected
  target RMS; adaptation speed controls how quickly it follows level changes.

The native callback only downmixes into fixed-size chunks and attempts a
non-blocking bounded-queue write. FFT and smoothing run on a worker. If the
queue is full, the chunk is dropped and the overrun counter increases. A
callback error resolves all audio matrix sources to zero. If samples stop
arriving without an error, the analysis worker clears the last reading after
250 ms and resumes when samples return. Audio meters remain visible in the
toolbar during Show Mode. Select capture-card audio separately from its video;
video-file soundtracks are not analyzed by the video decoder.

Beat phase ramps from 0 to 1 every beat. Bar phase ramps from 0 to 1 across
four beats. Both follow the internal tempo clock and retain phase when BPM
changes.

## Tempo

The always-visible toolbar provides BPM and **Tap tempo**, including Show Mode.

Enter BPM directly or use:

- **Tap**: establishes tempo after two taps and averages recent taps.
- **½**: halves the current BPM.
- **×2**: doubles the current BPM.

Tempo changes preserve the current musical position. The toolbar displays beat
position, beat phase and four-beat bar phase.

Tempo can also come from an external MIDI beat clock, and VIRTUAL can clock
other gear itself. Both live in **Setup → MIDI control → Clock sync**; while an
external clock is locked, the BPM field, **Tap**, **½** and **×2** are disabled
because the incoming clock owns the tempo. See
[MIDI beat-clock sync](MIDI_SYNC.md).

## Mixing and emergency controls

Assign decks to Bus A or Bus B, then use the crossfader. Linear and equal-power
curves are available.

The **LAYERS** row under the crossfader sets the stacking order, bottom to top.
Click a deck to bring it to the top, or use ◀ / ▶ to move it one layer. The
order applies within each bus: the crossfader still blends Bus A against Bus B.
To keep one source on top during crossfades or modulated blends, pick it in
**Pin … over mix**. A pinned deck is drawn over the crossfaded result, so the
crossfader never fades it out; its own level, blend mode, solo and bypass still
apply. **Reset** restores A–D stacking and unpins. Both settings are saved with
the project.

The **Layers** card in the Program panel lists the decks from top to bottom.
Every layer control is MIDI
learnable: arm **MIDI Map** and click a deck letter (to top), ↓ / ↑,
**Pin** or **Reset order**. Pads learn as momentary for the reorder triggers and as toggles
for Pin. The top bar's BLACKOUT and Freeze and the clip grid's mute buttons are
learnable too.

### Mapping any button

Almost every button, toggle and choice in the app can be mapped to a pad or
button on a controller: arm **MIDI Map**, click the on-screen button (it is
outlined like the sliders), then press the controller button. Right-click clears
the mapping. Pads learn as momentary presses, and a press does exactly what a
mouse click would: it toggles a checkbox, picks a choice (Bus A/B, Loop or Play
once, blend mode, quantize, resolution, …) or runs an action (Eject, presets,
New seed, Reset chain, Save, Scan journals, …).

- A mapped press reaches the clip grid, every inspector tab of every deck and
  the Program panel whichever workspace, tab or deck you are looking at.
  Buttons in the Edit, Audio and Setup workspaces, a collapsed section or a
  closed window act only while they are on screen, and Show Mode still locks
  what it hides. A press that finds no button is not saved for later. Effect
  presets and blend modes respond while their menu is closed.
- Disabled buttons ignore presses, as they ignore clicks.
- Buttons that open windows (**Generator controls…**, **MIDI**, **Appearance**,
  **Open output**) keep working while MIDI Map is armed, so you can open any
  window and map the controls inside it. Shift-click one of them to map the
  button itself; right-click clears its mapping.
- Not mappable: file-picker buttons (Open…, Save As…, Relink…), the clip
  right-click menu, dropdown device lists, the custom-colour editor, and the
  MIDI Manager and learn controls themselves.
- Mappings save with the project and survive layout and theme changes, because
  each button has a fixed internal key. In the MIDI Manager a button mapping is
  listed by name once that button has been drawn this session.

Stage-safety shortcuts:

| Key | Action |
|---|---|
| `B` | Toggle master blackout |
| `Space` | Toggle master freeze |
| `O` | Toggle the clean program output |
| `Left` / `Right` | Move the crossfader |
| `Home` | Center the crossfader |
| `1`–`8` | Launch a scene |
| `Cmd/Ctrl+S` | Save the current project (asks for a location when none is set) |
| `Cmd/Ctrl+Shift+S` | Save As… (not in Show Mode) |
| `Cmd/Ctrl+O` | Open a show (not in Show Mode) |

Single-key shortcuts only act when no modifier is held and no text field
has keyboard focus, so typing a project path or take name never triggers
blackout, freeze, output or scene launches. `Cmd/Ctrl+S` and `Cmd/Ctrl+O`
work everywhere.

## Program output

VIRTUAL renders the mixer once into an offscreen program texture. The operator
window previews that texture beneath the controls, while the separate
**VIRTUAL · PROGRAM** window presents it without UI.

In **Setup → Output**:

- Show or hide **Program output**
- Toggle borderless **Fullscreen**
- Select a connected display and refresh the list after reconnecting hardware
- Select 720p, 1080p or UHD composition resolution
- Enter a custom width and height, then click **Apply**
- Show a color-bar/grid **Test card** or magenta **Identify** frame

The selected display receives the window and borderless fullscreen target.
Press `Escape` to leave fullscreen. Display preference, output visibility,
fullscreen state, composition resolution and calibration-overlay state are
stored in the project. Press `O` for an immediate output-window disable/enable
action.

### NDI output

Expand **Setup → Network output · NDI** and turn on **Send program over NDI** to
publish the program frame to NDI receivers on the local network, such as OBS,
Resolume, TouchDesigner, vMix or NDI Studio Monitor. Receivers list the source
as `MACHINE (name)`; the default name is **VIRTUAL Program** and changing it
restarts the sender.

- NDI needs the free NDI runtime, installed with NDI Tools from ndi.video.
  VIRTUAL does not bundle it. Without it the panel says the runtime was not
  found and nothing else changes. VIRTUAL also honours `NDI_RUNTIME_DIR_V6`
  and `NDI_RUNTIME_DIR_V5`.
- The program frame is read back from the GPU only while at least one
  receiver is connected, so an idle NDI output costs nothing. The toolbar
  **NDI** dot is green while a receiver watches and red if NDI failed to start.
- Frames are sent at the composition resolution, unaffected by projection
  mapping, from a background thread. A slow network or receiver drops frames
  (counted in the panel) rather than slowing the show; expect one or two
  frames of extra latency.
- The setting and source name are saved with the project, and the toggle can
  be mapped to a MIDI button.

NDI® is a registered trademark of Vizrt NDI AB.

### Projection mapping

Expand **Setup → Projection mapping · corner pin, crop & masks** to calibrate
the projector. Calibration changes only the external **VIRTUAL · PROGRAM**
output; the operator preview stays undistorted.

1. Turn on **Test card**, then **Map the external output**.
2. Drag the **TL / TR / BR / BL** handles until the projected image lands on the
   surface. **Exact corner coordinates** accepts typed values (0–1 of the
   output) for fine adjustment.
3. **Source crop** (left / top / right / bottom) chooses which part of the
   program fills the pinned quad.
4. **Blackout masks** hide up to four rectangles in projector coordinates, for
   example to keep light off a doorway or speaker stack. A zero-width or
   zero-height mask is off. Masks apply while mapping is on.
5. **Lock output** protects the calibration during the show.

Corners must stay clockwise and must not cross; an invalid edit is not applied
and the last valid calibration is kept. Calibration is saved with the project.
**Reset calibration** restores the full frame without turning mapping off.

Expand **Output health** to verify the current display, swapchain size,
composition size and FIFO presentation mode. The counters distinguish
presented and skipped frames, automatic reconfigurations, successful
recoveries, timeouts, occlusion, validation errors and display-topology
changes. Connected displays are polled every two seconds, so reconnecting an
adapter or projector updates the target list without restarting the app.

## MIDI controllers

Open **MIDI** in the top bar for the multi-controller manager. Connect any
number of detected devices; each remains independently identified, metered and
mapped. Press **MIDI MAP MODE**, click a highlighted control in the operator
surface, then move a knob, encoder, fader or button. Right-click a highlighted
control to clear its assignments. The top-bar **MAP** indicator exits mapping
mode from anywhere in the interface.

The compact **MIDI control** panel remains available in Setup for target-list
learning and detailed mapping edits. **Cancel learn** exits without changing a
mapping; **Clear target** removes every mapping for the selected target.
Individual rows can also be removed.

Each row supports:

- **Absolute** for normal knobs/faders and pitch bend.
- **Momentary** for press/release behavior.
- **Toggle** for one-button latching.
- **Relative offset** for encoders centered on value 64.
- **Relative 2's comp** for encoders sending `1`/`127` increments.
- Editable output minimum/maximum, inversion and pickup/soft takeover.

Learning picks sensible defaults. Pads and keys become **Momentary** on clip,
scene, restart, select and tap targets, so a soft velocity-sensitive hit still
fires, and **Toggle** on blackout, freeze, play and enable switches. Knobs get
the target's natural range, for example 0.5–2× for deck speed. Toggle always
flips the control's current state, even after it was changed on screen. With
pickup enabled, a control re-arms whenever its value moves from another source,
and catches up as soon as the hardware reaches or sweeps past it. A **shared**
tag marks a physical control that drives more than one target.

Mappings cover crossfader/master controls, all four deck transports and
levels, clip and scene launches, effects, LFO parameters and modulation-matrix
routes. Blackout and master freeze act immediately; clip and scene launches
still follow the current quantization setting.

**Clock sync** in the same panel selects the tempo master, pins which device
may clock the show, and connects a destination for outgoing clock. Sync
messages never take part in learn, so one device can both clock the show and
drive mapped controls.

The activity line shows received packets, queue drops and parse errors per
device. If a requested controller disappears, VIRTUAL keeps its mappings,
shows it as waiting in MIDI Manager and attempts to reconnect every two
seconds. Use **Disconnect** or **Forget** to stop that automatic reconnect
intent. The requested controller set is stored with the project; controllers
from a previous project do not remain live after another rig is opened.

## Projects and recovery

The **File** menu opens and saves `.virtual` files, and **Open recent** lists the
last ten shows opened or saved on this machine. **Setup → Project** does the same
by typed path. Opening another show is blocked in
Show Mode. Clips inside the project's folder are stored relative to it, so
copy the whole show folder to move a show between drives or machines. Version-six projects store all 32
clip paths, per-slot trim/launch/beat settings, deck state, camera reconnect
settings, mixer values, transport, effects, per-deck algorithmic packages,
LFOs, modulation routes, tempo,
output settings, theme/layout choices, MIDI mapping data and requested MIDI
devices.
Version-one projects are upgraded when loaded.

Opening another show while the current one has unsaved changes asks
**Save**, **Discard** or **Cancel**. Save writes the current show to its own
file, asking for a location if it is untitled. The new show opens only after
that save succeeds and nothing changed while it was saving; otherwise the
current show stays open and the status explains why.

VIRTUAL writes a recovery autosave after changes and on close. Use **Recover
autosave** when the recovery copy is newer. A successful save retires the
show's autosave, so the offer only appears when unsaved work exists. A
recovered show saves to a new `<show> (recovered).virtual` beside the original
and never overwrites an existing file. Missing files remain represented in
their original slots. Select a missing slot and press **Browse and relink…**,
or right-click any path-bearing slot and choose **Relink media…**. The native
picker starts beside the previous file when that directory still exists.
Relinking preserves the slot's In/Out trim, launch mode and beat duration. If
the slot is live, a successful relink launches the replacement automatically.

## Move a show to another machine

**File → Pack show…** copies the show, every clip and timeline file it uses,
the lookup tables and clean plates of its effects, and any effect package that does not come with VIRTUAL into a new folder. The copy
continues in the background; **File → Stop packing** ends it and removes the
unfinished folder. An existing folder is never written to.

Open the `.virtual` file inside the pack on the other machine. Read the status
line when packing ends: a pack made while media was missing says **INCOMPLETE**
and names the files. Recorded takes stay behind.

- Copy anything in the pack's `effects` folder into the other machine's effect
  folder. VIRTUAL does not load effects from inside a pack.
- **File → Check show pack…** reads every file back and compares it with the
  pack's `show-pack.json`, to find files damaged or lost on the way. The project
  file itself is not compared, since you may have saved over it.

## Pre-show checklist

1. Run a release build on the actual show machine.
2. Confirm camera, audio and MIDI permissions.
3. Trigger every required clip and inspect media-health warnings.
4. Verify HAP clips report the direct path.
5. Exercise blackout and freeze.
6. Watch FPS and dropped/repeated/late counters.
7. Exercise every MIDI mapping, including pickup after moving a saved
   parameter away from the hardware position.
8. Disconnect and reconnect the controller and confirm activity resumes.
9. Save the project, close it, and verify restoration.
10. Select the stage display and verify the test card through the full signal path.
11. Disable sleep, automatic updates and unnecessary background applications.
