/* A library that does nothing, for the negative test: nobody is banned, nothing is judged. */
typedef struct { int family; unsigned char bytes[16]; int subnet; int exception; } idt3_ban_t;
int idt3_rs_sv_ban_is_banned( const idt3_ban_t *l, int n, const idt3_ban_t *v ) { return 0; }
int idt3_rs_sv_ban_judge( const idt3_ban_t *l, int n, const idt3_ban_t *a, int *at, unsigned char *gone ) { return 0; }
int idt3_rs_sv_ban_lift( const idt3_ban_t *l, int n, const idt3_ban_t *t, int e, unsigned char *gone ) { return 0; }
int idt3_rs_sv_ban_nth( const idt3_ban_t *l, int n, int e, int number ) { return -1; }
