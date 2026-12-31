// Bake-time only: staged as scripts/common.shader for q3map2 so
// trigger/caulk/clip brushes compile without any other game's
// shader set. Never packaged into pak0.pk3; build_pak.py stages
// it for the bake and leaves it out of the pack.
textures/common/trigger
{
	surfaceparm nodraw
	surfaceparm nonsolid
	surfaceparm trans
	surfaceparm trigger
}

textures/common/caulk
{
	surfaceparm nodraw
	surfaceparm nomarks
	surfaceparm nolightmap
}

textures/common/clip
{
	surfaceparm nolightmap
	surfaceparm nomarks
	surfaceparm nodraw
	surfaceparm nonsolid
	surfaceparm playerclip
	surfaceparm noimpact
}

textures/common/nodraw
{
	surfaceparm nodraw
	surfaceparm nonsolid
	surfaceparm nomarks
	surfaceparm trans
}
