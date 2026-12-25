//! Splits whole-frame work between a few threads.

/// Below this many items a thread costs more than it saves.
const WORTH_SPLITTING: usize = 60_000;
/// Four decks can each run a generator, so no single one takes the machine.
const MOST_THREADS: usize = 4;

pub(crate) fn threads(items: usize) -> usize {
    if items < WORTH_SPLITTING {
        return 1;
    }
    std::thread::available_parallelism()
        .map_or(1, |cores| cores.get() / 2)
        .clamp(1, MOST_THREADS)
}

/// Calls `work` with bands of whole rows and the index of each band's first
/// row. The result never depends on how many bands there are.
pub(crate) fn rows<T: Send>(items: &mut [T], width: usize, work: impl Fn(usize, &mut [T]) + Sync) {
    let height = items.len() / width.max(1);
    bands(items, width, threads(items.len()).min(height.max(1)), work);
}

pub(crate) fn bands<T: Send>(
    items: &mut [T],
    width: usize,
    count: usize,
    work: impl Fn(usize, &mut [T]) + Sync,
) {
    let height = items.len() / width.max(1);
    if count <= 1 || height < count {
        work(0, items);
        return;
    }
    let tall = height.div_ceil(count);
    std::thread::scope(|scope| {
        let work = &work;
        let mut parts = items.chunks_mut(tall * width).enumerate();
        let own = parts.next();
        for (index, part) in parts {
            scope.spawn(move || work(index * tall, part));
        }
        if let Some((_, part)) = own {
            work(0, part);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_row_is_visited_once_whatever_the_split() {
        for count in 1..7 {
            let mut items = vec![0u32; 5 * 23];
            bands(&mut items, 5, count, |first, part| {
                for (index, item) in part.iter_mut().enumerate() {
                    *item += (first * 5 + index) as u32 + 1;
                }
            });
            let want: Vec<u32> = (1..=5 * 23).collect();
            assert_eq!(items, want, "{count} bands");
        }
    }
}
