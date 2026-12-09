pub(crate) fn argmax(values: impl Iterator<Item = f64>) -> usize {
    let mut best = f64::NEG_INFINITY;
    let mut index = 0;
    for (i, v) in values.enumerate() {
        if v.is_nan() {
            return i;
        }
        if v > best {
            best = v;
            index = i;
        }
    }
    index
}

pub(crate) fn pairwise_sum(values: &[f64]) -> f64 {
    fn pairwise(v: &[f64]) -> f64 {
        if v.len() < 8 {
            return v.iter().sum();
        }
        if v.len() > 128 {
            let (a, b) = v.split_at((v.len() / 2) & !7);
            return pairwise(a) + pairwise(b);
        }
        let (chunks, tail) = v.as_chunks::<8>();
        let mut lanes = chunks[0];
        for row in &chunks[1..] {
            for (a, b) in lanes.iter_mut().zip(row) {
                *a += b;
            }
        }
        let [a, b, c, d, e, f, g, h] = lanes;
        tail.iter()
            .fold(((a + b) + (c + d)) + ((e + f) + (g + h)), |s, v| s + v)
    }
    values.chunks(8192).map(pairwise).sum()
}
