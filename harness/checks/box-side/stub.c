/* A library that sees every box in front, for the negative test. */
struct cplane_s;
int idt3_rs_box_on_plane_side( const float *mins, const float *maxs, const struct cplane_s *p ) { return 1; }
