/*
 * bench.c -- C twin of the probe guest bench command (106).
 *
 * Same algorithm, operation for operation, compiled with q3lcc/q3asm
 * the way a C game module is built. The check compares checksums
 * (must match the Rust guest exactly) and interpreter throughput.
 * This is a measurement fixture, not a game module: it links only
 * g_syscalls.asm, no bg_lib, because it uses no libc.
 */

typedef struct {
	float origin[3];
	float velocity[3];
	int health;
	int next_think;
} ent_t;

static ent_t ents[1024];

static int bench(int frames);

/* vmMain first: QVM entry is instruction 0. */
int vmMain(int command, int arg0, int arg1, int arg2, int arg3, int arg4,
	   int arg5, int arg6, int arg7, int arg8, int arg9, int arg10,
	   int arg11) {
	if (command == 106) {
		return bench(arg0);
	}
	return -1;
}

static int bench(int frames) {
	int i, frame;
	int checksum = 0;
	float dt = 0.05f;

	for (i = 0; i < 1024; i++) {
		ents[i].origin[0] = (float)i;
		ents[i].origin[1] = (float)(i % 64);
		ents[i].origin[2] = 0.0f;
		ents[i].velocity[0] = 0.5f;
		ents[i].velocity[1] = -0.25f;
		ents[i].velocity[2] = 1.0f;
		ents[i].health = 100;
		ents[i].next_think = i % 10;
	}
	for (frame = 0; frame < frames; frame++) {
		for (i = 0; i < 1024; i++) {
			ent_t *e = &ents[i];
			e->velocity[2] -= 800.0f * dt * 0.01f;
			e->origin[0] += e->velocity[0] * dt;
			e->origin[1] += e->velocity[1] * dt;
			e->origin[2] += e->velocity[2] * dt;
			if (e->origin[2] < 0.0f) {
				e->origin[2] = 0.0f;
				e->velocity[2] = -e->velocity[2] * 0.5f;
			}
			if (frame >= e->next_think) {
				e->health -= 1;
				e->next_think = frame + 10;
				if (e->health <= 0) {
					e->health = 100;
				}
			}
			/* Checksum avoids float-to-int casts: QVM CVFI
			 * rounds to nearest where Rust truncates, which
			 * differs on boundaries. Health and the bounce
			 * test still observe the integration. */
			checksum += e->health;
			if (e->origin[2] == 0.0f) {
				checksum += 1;
			}
		}
	}
	return checksum;
}

