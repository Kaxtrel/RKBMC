use salvo::prelude::*;

#[endpoint]
pub(super) async fn handle_pprof_index() -> &'static str {
    "rkbmc pprof not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_cmdline() -> &'static str {
    "rkbmc cmdline not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_profile() -> &'static str {
    "rkbmc profile not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_symbol() -> &'static str {
    "rkbmc symbol not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_create_symbol() -> &'static str {
    "rkbmc symbol creation not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_trace() -> &'static str {
    "rkbmc trace not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_allocs() -> &'static str {
    "rkbmc allocs not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_block() -> &'static str {
    "rkbmc block not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_goroutine() -> &'static str {
    "rkbmc goroutine not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_heap() -> &'static str {
    "rkbmc heap not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_mutex() -> &'static str {
    "rkbmc mutex not implemented"
}

#[endpoint]
pub(super) async fn handle_pprof_threadcreate() -> &'static str {
    "rkbmc threadcreate not implemented"
}
