//! The order of a mesh's triangles and vertices, for the graphics card's vertex cache: a triangle whose vertices were drawn just before
//! costs less. Greedy, after Tom Forsyth's description ("Linear-speed vertex cache optimisation"): each step draws the triangle whose
//! vertices score highest, for being recent and for having few triangles left.

const CACHE: usize = 32;

fn score(place: Option<usize>, left: usize) -> f32 {
    if left == 0 {
        return -1.0;
    }

    let recent = match place {
        // The last triangle's vertices score the same whatever their order in it, and less than those just before: no long thin strips.
        Some(0..=2) => 0.75,
        Some(p) => (1.0 - (p - 3) as f32 / (CACHE - 3) as f32).powf(1.5),
        None => 0.0,
    };
    recent + 2.0 / (left as f32).sqrt()
}

/// The triangles, reordered.
pub fn triangles(faces: &[[u32; 3]], vertices: usize) -> Vec<[u32; 3]> {
    // The triangles of each vertex, one vertex after the other; `left[v]` of them are still to be drawn, kept first.
    let mut start = vec![0usize; vertices + 1];
    faces.iter().flatten().for_each(|&v| start[v as usize + 1] += 1);
    for i in 0..vertices {
        start[i + 1] += start[i];
    }

    let mut left = vec![0usize; vertices];
    let mut of = vec![0u32; faces.len() * 3];
    for (t, face) in faces.iter().enumerate() {
        for &v in face {
            let v = v as usize;
            of[start[v] + left[v]] = t as u32;
            left[v] += 1;
        }
    }

    let mut scores: Vec<f32> = left.iter().map(|&n| score(None, n)).collect();
    let total = |scores: &[f32], t: usize| faces[t].iter().map(|&v| scores[v as usize]).sum::<f32>();
    let mut drawn = vec![false; faces.len()];
    let mut cache: Vec<u32> = Vec::with_capacity(CACHE + 3);
    let mut out = Vec::with_capacity(faces.len());
    let mut next = 0;
    while out.len() < faces.len() {
        let around = cache.iter().flat_map(|&v| &of[start[v as usize]..start[v as usize] + left[v as usize]]).map(|&t| t as usize);
        let best = around.max_by(|&a, &b| total(&scores, a).total_cmp(&total(&scores, b)).then(b.cmp(&a)));
        let t = best.unwrap_or_else(|| {
            while drawn[next] {
                next += 1;
            }

            next
        });
        drawn[t] = true;
        out.push(faces[t]);
        for &v in &faces[t] {
            let (s, n) = (start[v as usize], left[v as usize]);
            if let Some(i) = of[s..s + n].iter().position(|&x| x as usize == t) {
                of.swap(s + i, s + n - 1);
                left[v as usize] -= 1;
            }
        }

        cache.retain(|v| !faces[t].contains(v));
        cache.splice(0..0, faces[t]);
        for &v in cache.iter().skip(CACHE) {
            scores[v as usize] = score(None, left[v as usize]);
        }

        cache.truncate(CACHE);
        for (place, &v) in cache.iter().enumerate() {
            scores[v as usize] = score(Some(place), left[v as usize]);
        }
    }

    out
}

/// Numbers the vertices by their first use: the new triangles, and the old number of each new vertex.
pub fn by_first_use(faces: &[[u32; 3]], vertices: usize) -> (Vec<[u32; 3]>, Vec<u32>) {
    let mut new = vec![u32::MAX; vertices];
    let mut old = vec![];
    let faces = faces.iter().map(|f| {
        f.map(|v| {
            if new[v as usize] == u32::MAX {
                new[v as usize] = old.len() as u32;
                old.push(v);
            }

            new[v as usize]
        })
    });
    (faces.collect(), old)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Vertices the card has to compute for each triangle, with a cache of 16.
    fn cost(faces: &[[u32; 3]]) -> f32 {
        let (mut cache, mut misses) = (vec![], 0);
        for &v in faces.iter().flatten() {
            if !cache.contains(&v) {
                misses += 1;
                cache.insert(0, v);
                cache.truncate(16);
            }
        }

        misses as f32 / faces.len() as f32
    }

    #[test]
    fn a_shuffled_grid_gets_cheap_and_keeps_its_triangles() {
        const N: u32 = 40;
        let mut faces: Vec<[u32; 3]> = (0..N * N)
            .flat_map(|i| {
                let a = i / N * (N + 1) + i % N;
                [[a, a + 1, a + N + 1], [a + 1, a + N + 2, a + N + 1]]
            })
            .collect();
        for i in 0..faces.len() {
            let j = i * 7919 % faces.len();
            faces.swap(i, j);
        }

        let vertices = ((N + 1) * (N + 1)) as usize;
        let out = triangles(&faces, vertices);
        assert!(cost(&faces) > 2.0 && cost(&out) < 0.85, "{} {}", cost(&faces), cost(&out));
        let sorted = |mut f: Vec<[u32; 3]>| {
            f.sort_unstable();
            f
        };
        assert_eq!(sorted(out.clone()), sorted(faces));
        let (numbered, old) = by_first_use(&out, vertices);
        assert_eq!((numbered[0], old.len()), ([0, 1, 2], vertices));
        assert!(numbered.iter().zip(&out).all(|(n, o)| n.map(|v| old[v as usize]) == *o));
    }
}
