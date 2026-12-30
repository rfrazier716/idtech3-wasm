// E2E test-map color coding: the stress-rail palette and band
// shades (floor 0.45x, wall 0.8x, upper 0.6x, trim 1.0x,
// ceiling 0.25x), flat constant-color surfaces via $whiteimage
// so area identity reads unmistakably in screenshots and
// recordings. No binary assets. Gray is the neutral corridor.

textures/e2e/blue_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.09 0.2025 0.45 )
	}
}

textures/e2e/blue_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.16 0.36 0.8 )
	}
}

textures/e2e/blue_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.12 0.27 0.6 )
	}
}

textures/e2e/blue_trim
{
	{
		map $whiteimage
		rgbGen const ( 0.2 0.45 1 )
	}
}

textures/e2e/blue_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.05 0.1125 0.25 )
	}
}

textures/e2e/green_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.0675 0.405 0.135 )
	}
}

textures/e2e/green_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.12 0.72 0.24 )
	}
}

textures/e2e/green_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.09 0.54 0.18 )
	}
}

textures/e2e/green_trim
{
	{
		map $whiteimage
		rgbGen const ( 0.15 0.9 0.3 )
	}
}

textures/e2e/green_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.0375 0.225 0.075 )
	}
}

textures/e2e/orange_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.45 0.2025 0.045 )
	}
}

textures/e2e/orange_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.8 0.36 0.08 )
	}
}

textures/e2e/orange_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.6 0.27 0.06 )
	}
}

textures/e2e/orange_trim
{
	{
		map $whiteimage
		rgbGen const ( 1 0.45 0.1 )
	}
}

textures/e2e/orange_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.25 0.1125 0.025 )
	}
}

textures/e2e/purple_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.2925 0.135 0.45 )
	}
}

textures/e2e/purple_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.52 0.24 0.8 )
	}
}

textures/e2e/purple_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.39 0.18 0.6 )
	}
}

textures/e2e/purple_trim
{
	{
		map $whiteimage
		rgbGen const ( 0.65 0.3 1 )
	}
}

textures/e2e/purple_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.1625 0.075 0.25 )
	}
}

textures/e2e/yellow_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.45 0.3825 0.045 )
	}
}

textures/e2e/yellow_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.8 0.68 0.08 )
	}
}

textures/e2e/yellow_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.6 0.51 0.06 )
	}
}

textures/e2e/yellow_trim
{
	{
		map $whiteimage
		rgbGen const ( 1 0.85 0.1 )
	}
}

textures/e2e/yellow_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.25 0.2125 0.025 )
	}
}

textures/e2e/gray_floor
{
	{
		map $whiteimage
		rgbGen const ( 0.3 0.3 0.3 )
	}
}

textures/e2e/gray_wall
{
	{
		map $whiteimage
		rgbGen const ( 0.38 0.38 0.38 )
	}
}

textures/e2e/gray_upper
{
	{
		map $whiteimage
		rgbGen const ( 0.26 0.26 0.26 )
	}
}

textures/e2e/gray_trim
{
	{
		map $whiteimage
		rgbGen const ( 0.5 0.5 0.5 )
	}
}

textures/e2e/gray_ceiling
{
	{
		map $whiteimage
		rgbGen const ( 0.16 0.16 0.16 )
	}
}

// Lightmapped gray for t_gallery's lighting exhibit: palette
// shaders are unlit rgbGen const, so colored lights cannot read
// on them; this one multiplies the lightmap over flat gray.
textures/e2e/gray_lit
{
	{
		map $whiteimage
		rgbGen const ( 0.55 0.55 0.55 )
	}
	{
		map $lightmap
		blendFunc filter
		rgbGen identity
	}
}
