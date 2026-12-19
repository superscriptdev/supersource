//! Doing the same to many things, on as many of the processor's cores as there are. The answers come in the order of the things.

/// So little work is done on the caller's thread alone, since starting others would take longer.
const FEW: usize = 8;

pub fn each<'a, T: Sync, R: Send>(all: &'a [T], what: impl Fn(&'a T) -> R + Sync) -> Vec<R> {
    each_with(all, || (), |_, one| what(one))
}

/// The same, where each thread keeps something of its own from one thing to the next.
pub fn each_with<'a, T: Sync, K, R: Send>(
    all: &'a [T],
    keep: impl Fn() -> K + Sync,
    what: impl Fn(&mut K, &'a T) -> R + Sync,
) -> Vec<R> {
    let threads = std::thread::available_parallelism().map_or(1, |count| count.get()).min(all.len() / FEW + 1);
    let run = |some: &'a [T]| {
        let mut kept = keep();
        some.iter().map(|one| what(&mut kept, one)).collect::<Vec<R>>()
    };
    if threads == 1 {
        return run(all);
    }
    std::thread::scope(|scope| {
        let parts: Vec<_> = all.chunks(all.len().div_ceil(threads)).map(|some| scope.spawn(|| run(some))).collect();
        parts.into_iter().flat_map(|part| part.join().unwrap_or_else(|why| std::panic::resume_unwind(why))).collect()
    })
}
