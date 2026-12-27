// stress-rail zone color coding (S5 pin in spec.md). Flat
// constant-color surfaces so zone identity reads unmistakably
// under software GL and in recordings; no binary assets.
// Colors match spec.json zone_colors_rgb (HUD uses same values).
// floor = 0.45x, wall band = 0.8x, upper wall = 0.6x (S6:
// was OpenArena concrete, read as broken beige in S5),
// trim/pillars = 1.0x, ceiling = 0.25x of the zone color.
// Corridor surfaces are intentionally neutral gray (S6).

textures/stressrail/zone0_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.09 0.2025 0.45 )
	}
}
textures/stressrail/zone0_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.16 0.36 0.8 )
	}
}
textures/stressrail/zone0_trim
{
	{
		map $whiteimage
		rgbGen const ( 0.2 0.45 1.0 )
	}
}
textures/stressrail/zone0_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.05 0.1125 0.25 )
	}
}
textures/stressrail/zone1_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.0675 0.405 0.135 )
	}
}
textures/stressrail/zone1_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.12 0.72 0.24 )
	}
}
textures/stressrail/zone1_trim
{
	{
		map $whiteimage
		rgbGen const ( 0.15 0.9 0.3 )
	}
}
textures/stressrail/zone1_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.0375 0.225 0.075 )
	}
}
textures/stressrail/zone2_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.45 0.2025 0.045 )
	}
}
textures/stressrail/zone2_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.8 0.36 0.08 )
	}
}
textures/stressrail/zone2_trim
{
	{
		map $whiteimage
		rgbGen const ( 1.0 0.45 0.1 )
	}
}
textures/stressrail/zone2_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.25 0.1125 0.025 )
	}
}
textures/stressrail/zone3_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.2925 0.135 0.45 )
	}
}
textures/stressrail/zone3_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.52 0.24 0.8 )
	}
}
textures/stressrail/zone3_trim
{
	{
		map $whiteimage
		rgbGen const ( 0.65 0.3 1.0 )
	}
}
textures/stressrail/zone3_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.1625 0.075 0.25 )
	}
}
textures/stressrail/zone4_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.45 0.3825 0.045 )
	}
}
textures/stressrail/zone4_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.8 0.68 0.08 )
	}
}
textures/stressrail/zone4_trim
{
	{
		map $whiteimage
		rgbGen const ( 1.0 0.85 0.1 )
	}
}
textures/stressrail/zone4_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.25 0.2125 0.025 )
	}
}

textures/stressrail/zone0_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.12 0.27 0.6 )
	}
}

textures/stressrail/zone1_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.09 0.54 0.18 )
	}
}

textures/stressrail/zone2_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.6 0.27 0.06 )
	}
}

textures/stressrail/zone3_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.39 0.18 0.6 )
	}
}

textures/stressrail/zone4_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.6 0.51 0.06 )
	}
}

textures/stressrail/corridor_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.3 0.3 0.3 )
	}
}

textures/stressrail/corridor_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.38 0.38 0.38 )
	}
}

textures/stressrail/corridor_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.26 0.26 0.26 )
	}
}

textures/stressrail/corridor_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.16 0.16 0.16 )
	}
}
