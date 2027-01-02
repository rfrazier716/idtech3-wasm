// Sandbox zone palette: flat constant-color surfaces via
// $whiteimage so area identity reads unmistakably in screenshots
// and recordings. Band shades: floor 0.45x, wall 0.8x, upper
// 0.6x, trim 1.0x, ceiling 0.25x. No binary assets; gray is the
// neutral lane. Generated values are committed as text; edit
// here directly.

textures/sandbox/blue_floor
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.09 0.2025 0.45 )
	}
}

textures/sandbox/blue_wall
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.16 0.36 0.8 )
	}
}

textures/sandbox/blue_upper
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.12 0.27 0.6 )
	}
}

textures/sandbox/blue_trim
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.2 0.45 1 )
	}
}

textures/sandbox/blue_ceiling
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.05 0.1125 0.25 )
	}
}

textures/sandbox/green_floor
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.0675 0.405 0.135 )
	}
}

textures/sandbox/green_wall
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.12 0.72 0.24 )
	}
}

textures/sandbox/green_upper
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.09 0.54 0.18 )
	}
}

textures/sandbox/green_trim
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.15 0.9 0.3 )
	}
}

textures/sandbox/green_ceiling
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.0375 0.225 0.075 )
	}
}

textures/sandbox/orange_floor
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.45 0.2025 0.045 )
	}
}

textures/sandbox/orange_wall
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.8 0.36 0.08 )
	}
}

textures/sandbox/orange_upper
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.6 0.27 0.06 )
	}
}

textures/sandbox/orange_trim
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 1 0.45 0.1 )
	}
}

textures/sandbox/orange_ceiling
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.25 0.1125 0.025 )
	}
}

textures/sandbox/purple_floor
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.2925 0.135 0.45 )
	}
}

textures/sandbox/purple_wall
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.52 0.24 0.8 )
	}
}

textures/sandbox/purple_upper
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.39 0.18 0.6 )
	}
}

textures/sandbox/purple_trim
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.65 0.3 1 )
	}
}

textures/sandbox/purple_ceiling
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.1625 0.075 0.25 )
	}
}

textures/sandbox/yellow_floor
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.45 0.3825 0.045 )
	}
}

textures/sandbox/yellow_wall
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.8 0.68 0.08 )
	}
}

textures/sandbox/yellow_upper
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.6 0.51 0.06 )
	}
}

textures/sandbox/yellow_trim
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 1 0.85 0.1 )
	}
}

textures/sandbox/yellow_ceiling
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.25 0.2125 0.025 )
	}
}

textures/sandbox/gray_floor
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.3 0.3 0.3 )
	}
}

textures/sandbox/gray_wall
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.38 0.38 0.38 )
	}
}

textures/sandbox/gray_upper
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.26 0.26 0.26 )
	}
}

textures/sandbox/gray_trim
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.5 0.5 0.5 )
	}
}

textures/sandbox/gray_ceiling
{
	surfaceparm nolightmap
	{
		map $whiteimage
		rgbGen const ( 0.16 0.16 0.16 )
	}
}

// Lightmapped surfaces: palette shaders are unlit rgbGen
// const, so point lights cannot read on them; these multiply
// the lightmap over a flat tint. gray_lit is the north-room
// monolith, backstop_lit the target backstop wall.
textures/sandbox/gray_lit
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

textures/sandbox/backstop_lit
{
	{
		map $whiteimage
		rgbGen const ( 0.35 0.55 0.35 )
	}
	{
		map $lightmap
		blendFunc filter
		rgbGen identity
	}
}

// Flat fill for the menu: a 2D shader whose color is whatever the
// client sets (vertex color) over the built-in white image. Not
// a surface shader; nothing in the map uses it.
sandbox/ui_solid
{
	nopicmip
	nomipmaps
	{
		map $whiteimage
		blendFunc blend
		rgbGen vertex
		alphaGen vertex
	}
}
