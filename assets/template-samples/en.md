---
title: Where the City Meets the Trail
subtitle: Four seasons along a river valley
author: Lin Lan
organization: Field Atlas
date: 2026-10-18
documentId: FIELD-016
version: v1.2
lang: en
---

# Following the river

At six in the morning the canal is still misty. The trail runs north, past old warehouses and bridge piers. Two kilometres on, the river widens and the concrete path gives way to gravel.

## Starting at the old bridge

We chose three stops along the same path. Each month we walk the route in the same direction, recording the colour of the canopy, the surface of the river and the birds we hear.

| Location | Distance | Habitat | Observations |
| :--- | ---: | :--- | :--- |
| Stone bridge | 0.0 km | Old wharf | Water level and flow |
| Reed beds | 1.6 km | Wetlands | Birds and grasses |
| North pass | 3.8 km | Woodland | Trees and light |

## The same places in different seasons

In March the entire sky fits under the bridge. By July the willows hang so low that only a strip of blue remains. We leave a piece of the stone rail in the corner of each photograph to line up the views.

> In the first photo of autumn the hillside is still green. The first sign of the season is a yellow leaf turning slowly in the current.

## Organising field notes

Group photographs by **location and date**. Keep the camera direction and a few notes from each stop alongside the images.

```python
for stop in route.stops:
    series = photos.by_location(stop).sort_by("date")
    album.add(stop.name, series)
```

- [x] Match the camera angles at all three sites
- [ ] Record the shoreline as the water recedes
