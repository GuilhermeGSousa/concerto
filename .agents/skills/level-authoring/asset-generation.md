# One asset, start to finish

For one piece of `assets.md`. The box in the piece's scene is the
specification: its size is what you ask for and what you fit to.

Meshy's tools are named here by what they do. Before the first asset of a
session, list the Meshy server's tools and write the real names beside each
step in `assets.md`'s header, so every asset uses the same ones. Meshy's API
refuses every paid task on the free plan; check the balance first, and if the
first task is refused for the plan, stop and tell the owner.

## Steps

1. **Concept image.** Text to image. The prompt is, in order: the art
   direction's prefix, verbatim; the piece and what it is for; its size in
   metres and its proportions in words ("six times as tall as it is wide");
   and `single object, plain background, three-quarter view`. Give the
   negative prompt. Where the tool takes a reference image, give one of the
   art direction's.

   Text alone rarely holds proportions, and image to 3D follows the image's
   proportions, not the prompt's. For a piece whose shape matters, render its
   grey box first: `place_asset` the piece in the calibration scene,
   `set_camera` at a three-quarter view, `screenshot`, `delete_entity`. Then
   use image to image with that render as the only reference, the prompt as
   above with `repaint the grey box in the reference as the <piece>, keeping
   its exact outline, size and camera`. It keeps the box's outline. With a
   second reference, such as an earlier concept, it copies that image and
   drops the box. It can put a detail on the wrong face, such as a lamp's
   lens on its end; then make the next image from text alone, naming the
   face the detail is on.

   Two shapes image to 3D does not make:

   - An open or hollow piece comes back filled in: an open cabinet seen from
     the side became a closed one. Make the image look straight into the
     opening.
   - A piece much more than three times as long as it is wide does not hold
     in one image. Make one module of it, such as a 3.5 m section of a 14 m
     tower, and `place_asset` it several times in the piece's scene with
     `placements`, each with its `position` and `scale`.

   Read the image against the art direction before going on: palette, shape
   language, wear. If it is out of family, write a new prompt. Up to three
   images per piece; these are not attempts.

2. **Image to 3D**, from the accepted image, with PBR textures, at the
   triangle target of the piece's role. If it comes back over the target,
   remesh to it. Each generation is an attempt; a remesh is not.

3. **Download** the GLB to `assets/levels/<level>/art/<piece>.glb`, without
   the loose texture files. A regenerated asset replaces the file, so a piece
   has one import whatever its attempts.

   **Albedo.** Meshy's base colour runs below the art direction's floor,
   often for a quarter of the texture, and the reviewer cannot read texture
   pixels. Before importing, clamp it: take the base colour image out of the
   GLB (it is a JPEG), and in Blender's Python, run headless, lift every pixel
   whose linear luminance is under the floor by the difference and scale
   down every one over the ceiling; put the result back into the GLB as a PNG
   in place of the JPEG, the mesh untouched. Record in `assets.md` the share
   of pixels outside the range before and after.

4. **Import** with `import_source`, `source` that path. The answer lists the
   scene it made, under `content/levels/<level>/art/<piece>/`. An import that
   replaces a texture or a material already on screen is drawn with the old one
   until the scene is opened again (#1241, #899): `open_asset` another scene,
   then this one.

   If the piece shows see-through gaps, `import_source` it again with
   `settings` of `{"sides": "Double"}`, then open another scene and this one
   again. Gaps that stay are holes in the mesh: go back to step 2.

5. **Fit.** `open_asset` the piece's scene. `place_asset` the import's scene
   with `fit_to` naming the box. The answer ends with a line such as

   ```
   fit scale 0.84 · fills 100% × 87% × 96% of 0.50 × 3.00 × 0.50 m
   ```

   Any axis under 85%: the model is never stretched. Either `delete_entity`
   what was placed and go back to step 1 or 2 with the proportions stated
   more strongly, or fit the box to the model:

   - Choose the axis the piece's purpose fixes, such as a locker's height
     beside the character, and size the model to the box on that axis. The
     box takes the model's size on the others.
   - Keep the piece's centre on the plan, and the wall, floor or ceiling it
     stands against.
   - Do not fit the box if the new one would narrow the route, stand in a
     door, block a shot's sight line or meet another piece: regenerate
     instead.
   - Set the box's `Transform` scale and translation in the piece's scene,
     then `place_asset` with `fit_to` again; it should fill 98% or more on
     every axis.
   - Record it as a change after gate 2: the row's box in `assets.md` with
     the size it was, the brief's Pieces table and a section of the brief
     headed `Changed after gate 2`, and `layout.svg`. The owner reads it at
     the next gate.

   When the fill is 85% or more on every axis, `remove_component` the box's
   `MeshComponent`, which leaves its collider, and `save`. For a cylinder,
   delete its `Mesh` child instead.

   A call that answers `refused` says why: the import has no mesh, a mesh
   failed to load, or the box has no size on one axis.

   Image to 3D puts the piece's front toward +Z, and `fit_to` turns the
   asset as the box is turned. For a front that faces another way, turn the
   box a quarter turn in the piece's scene, not the model. A piece that hangs
   from a ceiling comes out standing: place it with `position` and `scale`,
   set its `rotation` upside down, and `measure` it against the box, since
   `fit_to` does not turn it over. Screenshot the piece from its front before
   saving.

6. **Check** in `content/levels/calibration.gasset`: `place_asset` the piece
   beside the character, `screenshot` to
   `captures/<pass>/calibration-<piece>.png`, then `delete_entity` it. Do not
   save the calibration scene with the piece in it.

7. **Record** the row in `assets.md`: the concept image's path, the Meshy
   task, the triangles Meshy reported, the attempts, the status.

## Trim

A trim piece follows the steps above, with these differences.

- **Box.** `place_shape` it with `collider: false`: the structure's boxes are
  the collision. A ceiling piece's box is turned so the model's front, +Z,
  looks down, and its face sits at the box's bottom.
- **Image.** The art direction's prefix asks for switches and dials, and a
  plain plate comes back as a machine. Say what the piece has no more of:
  "no switches, no dials, no machinery: only the plate". A flat piece seen
  from the front, slightly turned to show its thickness, makes a flat model.
  An image that is right but for something beside the piece may be cropped
  to the piece before image to 3D; record the crop as its own concept file.
- **Depth.** Image to 3D makes a plate thinner or thicker than asked. Fit the
  box's depth to the model; the face is what the plan fixes.
- **Placing.** `place_asset` the piece with `placements`, one call per kind,
  under a `Trim` group in `Pieces`. Work the positions out from each
  structure box's `inspect`ed translation and scale, not from the plan:
  - Sink each piece 2 cm into the face it covers, so only its relief stands
    out and props against the wall still meet it.
  - Let a run of panels continue into the next wall's box at an inside
    corner; the box hides it.
  - Where a span is not a whole number of modules, spread them to fill it
    and overlap, each overlapping piece 4 mm deeper than the last, or they
    flicker. A taller wall takes the module scaled up, never stretched.
  - A floor piece's walking surface stands no more than 5 mm above the
    floor, so the scatter dropped on it still shows. Its bounds take in
    bolts and studs: open the piece, look at it from the side, and set the
    surface by eye, not the top of its box, or the floor hides all but the
    bolts.
  - The same plate covers the floors outside, a pad, an apron or the faces
    of a plinth, with its base colour scaled to the palette's colour there,
    and turned with its group to a slope or a face.
- **Frames.** A door frame is as deep as the wall plus a little, so it shows
  on both faces. Text alone makes the opening too narrow and too low: build
  the doorway's frame from three grey boxes in the calibration scene, the
  two jambs and the lintel with the doorway's exact opening, render it, and
  make the image from that render alone, asking for chevrons only as a
  narrow strip on the inside edge. A frame whose opening still comes out
  narrower than the doorway needs a collider box in each jamb and a change
  after gate 2, and must still meet the metrics.
- **Metal.** Meshy marks every piece fully metallic, and with nothing to
  reflect the engine draws metal dark: a floor of tread plate swallows the
  pools of light the plan asks for. Lower `metallicFactor` in the GLB's
  material before importing, as the albedo clamp edits its image.
- **Light after trim.** Trim brings cream and pale faces close to the
  lights. A light hung above its source washes the walls and ceiling; move
  it down to the source's face so its pool falls on the floor, and check
  every room's brightest mass against the greybox picture before the review.

## When it is out of style

One retexture against the art direction's reference images, which counts as an
attempt. Then steps 3 to 6 again.

## When it will not come right

After three attempts mark the piece `blocked` in `assets.md` with one line on
what went wrong each time. Its grey box stays. Its last import stays on disk
and is named in the row: no tool deletes an asset yet (#1184, #239). Go on to
the next piece and report the blocked ones at the gate.

## The calibration scene

Made once per game, the first time this procedure runs there: a plane of
10 m, the game's character standing at the origin, and one directional light
with no colour. If the editor has no way to stand the game's character in a
scene, use a `cylinder` shape of the character's height and twice its radius
in its place, and say so in `assets.md`. Save it and commit it with the
level.
