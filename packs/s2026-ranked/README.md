# 2026 ranked starter packs

Use a fixed-north minimap and centered 16:9 HUD. From the repository root run
`python3 scripts/fetch-map-assets.py --check` to download and verify in memory,
then omit `--check` to write the three PNGs under this directory's ignored
`maps/` folder. Requires Python 3 and curl. Pass the matching JSON as
`--pack` and PNG as `--map`. A manually supplied square, north-up overhead
PNG can use the same basename. Convert WebP to PNG before analysis.

The script pins the direct image URLs returned by the Apex Wiki MediaWiki
imageinfo API for [Storm Point MU2](https://apexlegends.wiki.gg/wiki/File:Storm_Point_MU2.png),
[E-District](https://apexlegends.wiki.gg/wiki/File:E-District.png) (both
2048 square) and [World's Edge MU5](https://apexlegends.wiki.gg/wiki/File:World%27s_Edge_MU5.png)
(4096 square). It checks HTTP 200, PNG signature, dimensions and SHA-256.
No third-party images are distributed here. Check usage rights before sharing.

## Evidence and limits

Inspected [Aditor 409fe1f](https://github.com/ShiQu1218/Aditor/tree/409fe1faa056059c9f33fe83b488897fa6d4bf3e)
under engine/tests/fixtures. Coordinates are [left, top, width, height].

* matches/screens.json places the minimap search region at [7,7,103,125]
  on 640×360. The 250×471 ranked_20261107_0815 contact sheet shows an
  approximately 80-pixel interior starting around (10,10) within that region.
  This gives [17,17,80,80] or [0.0265625,0.0472222,0.125,0.2222222].
  templates/scene/minimap_border and ranked_minimap support the same square
  for BR and ranked. ranked_16-54_590 and ranked_17-30_675 show menus.
* zh-TW/neg/downed_bleedout_b071900 has a bright prompt and thin red line
  around crop row 180. death_summary_a027500 and en/neg/death_recap_a048925
  show white and red damage rows on black. Local checks placed these 800×220
  strips at the banner origin (560,700) on 1920×1080. All three triggered.
  zh-TW/neg/squad_summary_a069500, ja/neg/match_result_a004225 and
  zh-TW/neg/drop_map_a038000 stayed negative. Two samples confirm a cue or
  spectating transition. Eight quiet seconds rearm detection. Recap-like
  summary rows and spectator-only recordings can still cause false positives.
* These strips omit the full summary and map boundaries. summary_tabs is
  only 240×24. The seven numeric summary rectangles and 0.16 scale are
  inherited example defaults. Legend and centered 90%-height map viewport
  [0.246875,0.05,0.50625,0.9] are estimates. POIs are approximate label
  anchors from the upper left. The M-key content rectangle ring_map is measured
  from a 1920×1080 ranked frame; ring_radius_ranges use normalized 1000×1000
  map coordinates. Verify both with full frames and paired landmarks as
  described in ../README.md before relying on stats or trajectories.
* Automatic rings register M-map pan/zoom against the map artwork when
  available, then fit white, cyan and orange circles. Without it, minimap arc
  points are projected through the player fix and accumulated
  across frames before fitting. Radius ranges and nested containment reject
  outliers; full-map fits take precedence over minimap arcs. Explicit ring
  crops and death timestamps independently replace their automatic results.
