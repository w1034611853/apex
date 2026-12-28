# Calibration

Copy [the example](schema/map-pack.example.json) per season and HUD layout.
Without --pack the probe uses the same uncalibrated example.

Use the largest centered 16:9 rectangle inside the capture. For each ROI,
subtract the rectangle origin from the top-left pixel and divide x and width
by rectangle width, y and height by rectangle height. Store [x,y,width,height]
within [0,1]. A stretched or off-center capture needs preprocessing.

Set season to a descriptive string. Crop minimap to a square centered on the
player. Measure two landmarks on both views. Set map_width_fraction to
(minimap crop width / landmark distance in crop) × (landmark distance on map /
full map width). Use the same zoom throughout. Set ring_map to the M-key map's
content rectangle and ring_radius_ranges to the six safe-zone limits in a
1000×1000 map coordinate system. Crop each summary field tightly around the
value including signs and the time separator. Keys are output verbatim.
