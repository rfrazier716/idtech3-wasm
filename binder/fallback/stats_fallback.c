// Weak no-op fallbacks for the rewrite-share counters (binder/src/stats.rs).
// The product defines both in engine/code/qcommon/common.c; those strong
// definitions are the only ones: binder/build.sh leaves this out of product builds. Stand-alone
// differential drivers (harness/checks/*) link the binder without counters;
// without this every seam call aborts there with "missing function".
__attribute__((weak)) void idt3_rewrite_enter( int seam ) { (void)seam; }
__attribute__((weak)) void idt3_rewrite_exit( void ) {}
