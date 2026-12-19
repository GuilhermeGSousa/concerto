# One asset, start to finish

For one piece of `assets.md`. The box in the piece's scene is the
specification: its size is what you ask for and what you fit to.

Meshy's tools are named here by what they do. Before the first asset of a
session, list the Meshy server's tools and write the real names beside each
step in `assets.md`'s header, so every asset uses the same ones.

## Steps

1. **Concept image.** Text to image. The prompt is, in order: the art
   direction's prefix, verbatim; the piece and what it is for; its size in
   metres and its proportions in words ("six times as tall as it is wide");
   and `single object, plain background, three-quarter view`. Give the
   negative prompt. Where the tool takes a reference image, give one of the
   art direction's.

   Read the image against the art direction before going on: palette, shape
   language, wear. If it is out of family, write a new prompt. Up to three
   images per piece; these are not attempts.

2. **Image to 3D**, from the accepted image, with PBR textures, at the
   triangle target of the piece's role. If it comes back over the target,
   remesh to it. Each generation is an attempt; a remesh is not.

3. **Download** the GLB to `assets/levels/<level>/art/<piece>.glb`. A
   regenerated asset replaces the file, so a piece has one import whatever its
   attempts.

4. **Import** with `import_source`, `source` that path. The answer lists the
   scene it made, under `content/levels/<level>/art/<piece>/`.

5. **Fit.** `open_asset` the piece's scene. `place_asset` the import's scene
   with `fit_to` naming the box. The answer ends with a line such as

   ```
   fit scale 0.84 · fills 100% × 87% × 96% of 0.50 × 3.00 × 0.50 m
   ```

   Any axis under 85%: `delete_entity` what was placed and go back to step 1
   or 2 with the proportions stated more strongly. Otherwise
   `remove_component` the box's `MeshComponent`, which leaves its collider,
   and `save`. For a cylinder, delete its `Mesh` child instead.

   A call that answers `refused` says why: the import has no mesh, a mesh
   failed to load, or the box has no size on one axis.

6. **Check** in `content/levels/calibration.gasset`: `place_asset` the piece
   beside the character, `screenshot` to
   `captures/<pass>/calibration-<piece>.png`, then `delete_entity` it. Do not
   save the calibration scene with the piece in it.

7. **Record** the row in `assets.md`: the concept image's path, the Meshy
   task, the triangles Meshy reported, the attempts, the status.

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
