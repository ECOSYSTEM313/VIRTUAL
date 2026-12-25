# Generators

A generator is a procedural deck source. In place of a clip or a camera, the
deck draws one of 38 patterns: recursive shapes, moving scenes, pictures drawn
by the live sound, and full-frame fields. It goes through the same path as a
camera, so deck effects, blend modes, transforms, modulation, Freeze and
**● Record clip** all work on it unchanged.

## Using it

1. Select a deck, open **Clip & source**, choose a pattern beside **Generator**
   and press **Load to deck X**. This replaces the deck's clip or video input,
   and it is allowed in Show Mode.
2. The controls are in a separate **Generator · Deck X** window. It opens when a
   generator becomes a deck's source and closes when the deck switches to
   something else. **Generator controls…** on the Deck page reopens it. Each
   generator deck has its own window.
3. Click a picture under **Looks** for a finished look, or a pattern on one of
   the tabs **Sound**, **Motion**, **Fields**, **2D shapes** and **3D shapes**.
   A pattern brings its own starting look, as pictured. Turn on **Keep
   settings** to change only the pattern.
4. Everything can be changed live. The stats line shows the kind of pattern, how
   much is drawn, the resolution and the time per frame. When the depth is shown
   in amber, it was lowered to stay inside the segment budget.
5. Settings and saved looks are stored in the project.

### Finding a look

| Button | What it does |
|---|---|
| **Surprise me** | A new pattern with random shape, colour, movement and modulation |
| **Mutate** | Small changes to the current look; the pattern, camera and sound stay |
| **Back** | Undoes the last look, pattern, Surprise me or Mutate, up to 24 steps per deck. Slider moves are not steps of their own |
| **Starting look** | The pattern's own starting look again |
| **New seed** | Another arrangement of the same look |
| **Keep this look** | Saves the settings in the project, up to 64 looks |

A saved look works on any deck. Right-click it to replace or delete it. A cue
can bring one in with its **Generator look** action, and **Record cue** saves the
look of every deck that is generating.

In the window, looks, Surprise me and Mutate never change the output size or
frame rate. A cue uses the size and rate saved with its look. These buttons
(except **Keep this look**), the looks and the patterns can be mapped to MIDI
pads. A mapped pattern pad always keeps the settings.

## Patterns

| Pattern | Dim | Colour / reveal order | Spread · Twist |
|---|---|---|---|
| Fractal Tree | 3D | trunk → tips | branch angle · branch roll |
| Recursive Spiral | 3D | trunk → tips | turn rate · roll |
| Mandala | 3D | trunk → tips | arm count and branch angle · roll |
| Koch Snowflake | 2D | along the path | bump angle (60° at default) |
| Crystal Growth | 3D | trunk → tips | side-branch angle · arm roll |
| Recursive Web | 2D | centre → rim | spoke count · ring swirl |
| Sierpinski Triangle | 2D | centre → edge | cell gap · cell rotation |
| Dragon Curve | 2D | along the path | fold angle (90° at default) · fold skew |
| Hilbert Curve | 2D | along the path | corner rounding |
| H-Tree | 2D | trunk → tips | child length ratio · branch rotation |
| Pythagoras Tree | 2D | trunk → tips | lean angle · alternating lean |
| Sierpinski Tetrahedron | 3D | centre → edge | cell gap · cell rotation |
| Menger Sponge | 3D | centre → edge | cube gap · cube rotation |
| Geodesic Sphere | 3D | centre → edge | fractal spikes · spike phase |
| Spirograph | 2D | along the path | lobe count · loop size |
| Torus Knot | 3D | along the path | winding count · tube radius |
| Chebyshev Curve | 3D | along the path | y phase · z phase (shape comes from degree x/y/z and polynomial mix) |
| Polynomial Contours | 3D | along the path | unused (shape comes from surface order, cross, contours and slice axis) |
| Supershape | 3D | along the path | unused (shape comes from symmetry and exponent) |

| Rose Curve | 2D | along the path | petals · inner radius |
| Lissajous | 2D | along the path | frequency ratio · phase |
| Spherical Weave | 3D | along the path | windings · latitude sweep |
| Möbius Ribbon | 3D | along the path | half twists · ribbon width |

### Sound

These draw the live audio input. Without one they stay still, and the window
says so. **Audio amount** sets how strongly they react.

| Pattern | Depth | Spread · Twist |
|---|---|---|
| Spectrum Bars | number of bars | bar width · mirrors the bars about the middle |
| Spectrum Ring | number of rays | inner circle · swirl |
| Oscilloscope | – | stacked copies · bends the line into a ring |
| Spectrum Terrain | number of ridges | height of the sound · hills that stay in silence |

### Motion

Scenes that never repeat a still shape. **Flow speed** sets their pace.

| Pattern | Depth | Spread · Twist |
|---|---|---|
| Wormhole | number of rings | bends · rotation along the tunnel (**Symmetry** sets the sides) |
| Starfield | number of stars | streak length · swirl |
| Plexus | number of points | reach of the links · how far points wander |
| Phyllotaxis | number of florets | floret size · divergence angle |
| Flow Field | number of particles | size of the currents · sideways drift. Best with trails |
| Strange Attractor | length of the thread | which of four attractors · its parameter |

### Fields

Pictures that fill the whole frame. Line width, echoes, tracing and depth fade
do not apply to them, so those controls are hidden.

| Pattern | Depth | Spread · Twist |
|---|---|---|
| Plasma | detail | size of the shapes · how strongly they fold |
| Liquid | number of drops | drop size · outline contrast |
| Julia Set | detail | shape · starting point of the morph |
| Cells | number of cells | wall thickness · how far cells wander |
| Reaction Diffusion | fineness | together: spots, worms or mazes |

### Notes on the shapes

The first six patterns follow the formulas in the earlier generator. Three
deliberate changes were made:

- **Recursive Spiral** draws 24 steps per arm, and each arm sprouts three
  smaller spirals.
- **Koch** bump angle and **Recursive Web** swirl now respond to spread and
  twist. Both are neutral at the default values.
- **Randomness** uses a seeded generator, so a seed always gives the same
  shape.

## Controls

| Group | Controls |
|---|---|
| Shape | depth (3–11 levels; each pattern maps this to its own useful range), scale, spread, twist, randomness, seed / New seed, **Flatten to 2D** |
| Motion & camera | rotate (turntable), tilt, spin (about the view axis), zoom, perspective, reveal, grow loop, Stop motion |
| Polynomial & surface | degree x/y/z (1–12), polynomial mix, surface order (even, 2–12), surface cross, contours (4–64), slice axis, symmetry, exponent |
| Recursive object echoes | echo copies (1–24), echo scale, echo x/y/z rotation, echo offset, echo fade |
| Line tracing | trace heads (1–8), trace length, trace speed, trace spread |
| Movement | flow speed (scenes and fields), **Tempo sync** |
| Colour | palette, hue, hue range, colour speed, saturation, lightness, brightness |
| Finish | glow, trails, kaleidoscope, line width, depth fade, transparent background |
| Sound and beat | audio amount: bass, mid and high bend the geometry (tree angle, length and roll; Koch bumps; web wobble and Z displacement; geodesic spikes), move the scenes and fields, and shift hue, saturation and lightness; beat pulse |
| Modulators | three, described below |
| Output | 540p / 720p / 1080p / square 1080 / portrait 720 / portrait 1080, at 24, 30, 50 or 60 fps (hidden in Show Mode) |

**Palettes.** *Hue* spreads colours around the colour wheel from the hue you set.
The other eleven (Sunset, Ocean, Ember, Aurora, Acid, Candy, Synthwave, Gold,
Glacier, Forest, Silver) are gradients. With one of those, hue shifts the
gradient and hue range sets how much of it the pattern spans.

**Glow** bleeds light out of bright parts. **Kaleidoscope** mirrors the picture
into 2 or more wedges; 1 is off. Both work on every pattern.

**Tempo sync** snaps rotation, spin, growth, tracing and flow to the nearest
musical length at the show's tempo. **Beat pulse** swells and brightens the
picture on every beat.

**Modulators** move one control each, around the value you set. The slider stays
where you left it and a dot beside it shows that something moves it. Sine,
Triangle, Ramp, Square, Random steps and Random drift repeat over a length in
beats. Beat, Bass, Mid and High push the control away from its value; a negative
amount pushes the other way. The pattern and the switches cannot be modulated.

**Neon**, **Fire**, **Ice** and **Mono** buttons apply *Hue* color presets and stop
hue drift; shape, motion and output settings are preserved. Hue drift can be
enabled again after choosing a preset. Spirograph and Torus Knot use depth
for curve detail, with seeded randomness and continuous closed seams.

**Chebyshev Curve** evaluates Tₙ(cos t) on each axis with its own degree;
polynomial mix blends toward a plain Lissajous. **Polynomial Contours**
slices the closed surface xⁿ + yⁿ + zⁿ + c·(x²y² + y²z² + z²x²) = 1 into
contour rings, solving for each ring's radius; slice axis picks
which axis the rings stack along. **Supershape** draws latitude and
longitude lines of a superformula solid.

**Echoes** repeat the whole object. Each copy is the previous copy rotated
by echo x/y/z (±180°), scaled by echo scale, offset along Z and dimmed by
echo fade. The segment budget is shared by all copies, so high copy counts
lower the effective depth.

**Tracing** draws only moving windows of each continuous path. Every path
carries its arc length, so heads travel at the same speed regardless of
segment density, partial segments are clipped exactly, and tails wrap around
closed curves. Trace spread staggers heads between separate paths. A trace
length of 1 (the default) draws the full wireframe.

**Traced sculpture** sets up 8 echoes with three moving trace heads and
trails; **Full wireframe** turns tracing back off. Defaults for every new
control (1 echo copy, trace length 1) leave existing projects looking exactly
as before.

## MIDI and OSC

Every slider and toggle in the generator window is a mappable target. Turn on
**MIDI Map** in the main window, click a generator control, then move a
controller; right-click a control to clear its mapping. Mappings are saved
with the project as `GeneratorParameter { deck, parameter }`.

Parameters have stable, append-only numeric IDs (listed in
`crates/virtual-generate/src/parameters.rs`). New controls are only ever
added at the end, so saved mappings keep pointing at the same control.
Values use the normalized 0–1 range and are scaled to each control's range.
Toggles switch at 0.5, and **pattern** (ID 45) steps through all patterns in
gallery order, which allows MIDI pattern switching. It now sweeps 38 patterns
instead of 23, so a knob or fixed value mapped to it before lands on different
ones; pads mapped to a pattern's own picture still choose that pattern.

| ID | Control | ID | Control | ID | Control |
|---|---|---|---|---|---|
| 0 | depth | 16 | lightness | 32 | echo copies |
| 1 | scale | 17 | brightness | 33 | echo scale |
| 2 | spread | 18 | line width | 34 | echo x |
| 3 | twist | 19 | depth fade | 35 | echo y |
| 4 | randomness | 20 | trails | 36 | echo z |
| 5 | rotate speed | 21 | audio amount | 37 | echo offset |
| 6 | tilt | 22 | degree x | 38 | echo fade |
| 7 | spin speed | 23 | degree y | 39 | trace heads |
| 8 | zoom | 24 | degree z | 40 | trace length |
| 9 | perspective | 25 | polynomial mix | 41 | trace speed |
| 10 | reveal | 26 | surface order | 42 | trace spread |
| 11 | grow speed | 27 | surface cross | 43 | flatten |
| 12 | hue | 28 | contours | 44 | transparent |
| 13 | hue range | 29 | slice axis | 45 | pattern |
| 14 | color speed | 30 | symmetry | 46 | flow speed |
| 15 | saturation | 31 | exponent | 47 | glow |
| 48 | kaleidoscope | 49 | palette | 50 | beat pulse |
| 51 | tempo sync | | | | |

OSC uses the same IDs: `/virtual/deck/{1-4}/generator/{id}` with a float 0–1.
Mapped generator controls are included in MIDI feedback and OSC feedback.

Framing fits the shorter output dimension, including portrait formats.
Trail decay and incoming brightness use elapsed time, keeping their 60 fps
appearance consistent at other frame rates.

With **Transparent background** on, alpha follows line brightness, so the
lines sit over lower decks under Normal blend. With it off, lines are drawn
on black.

## How it works

```text
deck UI edits DeckState::Generator in place
      │  (playback compares with the last-sent copy)
      ▼
DeckDecoder::update_generator ──► deck worker thread
                                    │ regenerate geometry only when a
                                    │ geometry input changes (quantised)
                                    │ modulators → lines or field
                                    ▼
                                 Picture (what to draw, no pixels yet)
                    ┌───────────────┴────────────────┐
                    ▼                                ▼
             graphics card                       processor
        lines or field → kaleidoscope       the same steps, into a
        → trails and glow → tone map        pooled RGBA8 frame
                    │                                │
                    ▼                                ▼
             texture, mixed in place ──► scheduler ──► GPU upload
```

- The `virtual-generate` crate contains no GPU, FFmpeg or UI code. `generate()`
  returns renderer-neutral segments, and `Geometry::to_buffers()` packs them
  as 6 position floats and 6 colour floats per segment. `Generator` holds one
  deck's animation state, plans each `Picture` and can draw it on the processor.
- **Graphics card.** `virtual-render` draws the same `Picture` with
  `shaders/generator.wgsl`, and the mixer uses the finished texture directly.
  Both versions share every formula. `cargo test -p virtual-render --test
  generators` draws every pattern both ways and fails if they drift apart.
  Shapes are still built on the processor, whichever one draws.
- **Without a graphics card.** At start VIRTUAL asks for a graphics card, then
  for a software graphics driver. It needs one of them to open its window. On a
  software driver, generators are drawn by the processor from the start.
- **When the card fails.** If a deck's drawing fails, stops answering for two
  seconds or cannot start, that deck carries on with the processor in the same
  frame. The generator window says so; turning **Draw on the graphics card** off
  and on tries again.
- **Choosing.** **Output → Draw on the graphics card** applies to all decks until
  VIRTUAL closes and is not saved with the show. Start with
  `VIRTUAL_GENERATORS=processor` to begin with it off.
- **Recording** a generator deck reads its picture back from the card, which
  costs a little time per frame.
- **Existing shows.** Every new control starts at its neutral value, so a saved
  generator draws the same picture as before.
- **Threads.** On the processor, lines, fields and finishing are split over up to
  four threads per generator, and never more than half the cores. The picture does not depend on
  how many are used.
- **Fields** are computed on a grid at most 640 wide (Reaction Diffusion on a
  coarser one) and enlarged smoothly, so 1080p costs little more than 720p.
- **Budget.** No pattern ever produces more than 200,000 segments. Each
  pattern estimates its segment count for a given depth and lowers the depth
  until the estimate fits. For example, Koch grows as 3·4ⁿ and stops at
  depth 8, Menger grows as 12·20ⁿ and stops at 3, and Mandala multiplies a
  full tree by its 8–32 arms. The recursion also stops as soon as the budget
  is used up.
- **Pacing.** The worker renders at the chosen frame rate and waits on its
  command channel between frames, so setting changes apply straight away.
  Like a camera, it drops frames when the render loop falls behind. Live
  audio and per-frame statistics pass through atomics, so the render thread
  never waits.
- **Cost.** Measured on one Mac (M3 Pro), 1080p, release build. Other machines
  will differ:

  | | Graphics card | Processor |
  |---|---|---|
  | One generator, per frame | 0.5–1.4 ms | 5–11 ms |
  | Four generators, per frame each | 1.6–3.9 ms | 9–20 ms |
  | Whole app, four generators at 60 fps | 0.7 cores | 7.4 cores |

  Measure the current machine with
  `cargo run --release -p virtual-render --example generators -- 4 card` (or
  `processor`). `cargo run --release -p virtual-generate --example contact_sheet
  -- sheet.bmp` renders every pattern and look on the processor.

## Not yet

- The deck's own LFO routes do not reach generator controls. The generator's
  three modulators do that job inside its window.
- Modulator settings and saved-look names cannot be set over OSC.
- Shapes are built by the processor, so changing the depth of a heavy shape can
  still cost a few milliseconds there.
- Seed, resolution and frame rate are not mappable.
- Generator decks are not included in session-journal crash recovery
  (camera decks aren't either). Project autosave does include them.

## Good to know

- **Orbit / Spin / Grow** change animation speeds without replacing the shape,
  colors or output settings. **Reset camera** restores tilt, zoom and
  perspective while keeping the current animation pose.
- The stats line flags frames that exceed the selected frame-rate budget. Lower
  depth, line width, resolution or fps when this persists; a geometry rebuild
  may cause a single brief warning.
- Changing or stopping the colour speed keeps the current color; selecting a
  different base hue resets the drift.
