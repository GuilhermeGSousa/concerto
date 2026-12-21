# Rubric

What `level-reviewer` checks. Each line passes or fails; a line that cannot be
read from what the reviewer was given fails, with what is missing.

The builder says which sections apply to the pass.

| Pass | Sections |
|---|---|
| Paper | Program lines 1 to 3 and 5 to 7, from the brief and the plan alone; Composition line 1, from `shots.toml` against the plan |
| Greybox | Program, Composition, Lighting, Scale, Collision |
| Finished corner and every later pass | All |

## Program

Read from the brief, `layout.svg`, `walk.md` and `scene_tree`. On paper there
is no scene and no walk: read "in the scene" as "on the plan".

1. Every space in the brief's table is on the plan and in the scene, at about
   its stated size.
2. Nothing is on the plan or in the scene that the brief does not name, as a
   space, as ground or a roof, or as a piece.
3. Every opening leads somewhere. No door onto a wall, no stair to nothing.
4. The walk reached every space.
5. Walls have thickness. Every roof and upper floor rests on walls or columns.
6. Every door and corridor meets the metrics. Every ramp is no steeper than
   the steepest slope.
7. The arrangement suits what the place is: a visitor would find the entrance,
   and rooms that serve each other are near each other.

## Composition

Per shot, read from its lit picture and the shot's `shows` line.

1. The picture shows what `shows` says it must. On paper: from the shot's
   position, looking at its target, the plan puts what `shows` names in view
   and nothing solid in the way.
2. There is one focal point, and the eye lands on it first.
3. The picture still reads with its colour ignored.
4. There is a foreground, a middle and a distance.
5. Density varies. Nothing is spread evenly; something is left empty.

## Style

From the finished corner on. Read from the unlit pictures, the calibration
captures and the art direction.

1. Every surface is inside the palette.
2. Nothing is brighter or darker than the albedo range, as `assets.md`
   measures each model's base colour. The unlit pictures carry exposure and
   tonemapping, so a dark or bright patch in them is a question to the
   builder, not a measurement.
3. Every asset belongs to one family in shape, wear and detail. Name each one
   that does not.
4. The accent colour is rare.
5. From the trim pass on: no face of structure shows bare in any shot. Each
   wall, floor, ceiling and door is covered by a piece of the brief's Trim
   table. Name each bare face and the shot.

## Lighting

Read from the lit pictures, the brief's lighting plan and `scene_tree`.

1. The key comes from the direction the plan gives.
2. Each space is as dark or as bright as the plan says.
3. Every light in the scene is in the plan's table and sits beside its source.
4. Nothing is pure black or blown out that the plan did not ask for.
5. From the trim pass on: the pattern of dark and bright matches the greybox
   picture of the same shot.

## Scale

Read from the lit pictures and the calibration captures.

1. Doors, stairs and ceilings are right against the character's height.
2. From the finished corner on: furniture and props are right against the
   character.

## Collision

Read from `find_entities`, `scene_tree` and the collider pictures.

1. `find_entities` for `MeshCollider` lists exactly the brief's entries.
2. Each collider picture agrees with its lit picture.
3. No piece has more than six boxes.
4. `walk.md` reports nowhere the character stuck.

## The answer

`PASS`, or `CHANGES` with a numbered list. Each item names:

- the shot, and the piece or space;
- the section and line it fails, as `Lighting 3`;
- what is wrong, in one sentence;
- what would pass.

Nothing else. No praise, no summary, no suggestions beyond the rubric.
