//! The calculation of the model.
//!
//! A weight has 8 bits, and each row of a matrix has its scale. A product of a matrix uses whole numbers:
//! 8 bits for the weight and 14 for the input. This is twice as fast as with floats, and the result is
//! nearly the same, because the input has 64 times more steps than the weight.

/// The numbers for one token, and the ones between the two steps at the end of a layer.
const WIDTH: usize = 384;
const WIDE: usize = 1_536;
const HEADS: usize = 12;
const HEAD: usize = WIDTH / HEADS;
const LAYERS: usize = 6;
const WORDS: usize = 30_522;
const POSITIONS: usize = 256;
/// The largest number of an input. A sum of 1,536 products with 127 is less than 2^31.
const LARGEST: f32 = 8_191.0;

pub struct Model {
    words: Matrix,
    positions: Matrix,
    kind: Vec<f32>,
    norm: Norm,
    layers: Vec<Layer>,
}

/// The weights stay in the file, one row for each output.
struct Matrix {
    scales: Vec<f32>,
    weights: &'static [u8],
    columns: usize,
}

struct Dense {
    matrix: Matrix,
    bias: Vec<f32>,
}

/// Gives the numbers of each token the mean 0 and the deviation 1, and then its own ones.
struct Norm {
    scale: Vec<f32>,
    bias: Vec<f32>,
}

struct Layer {
    query: Dense,
    key: Dense,
    value: Dense,
    joined: Dense,
    up: Dense,
    down: Dense,
    after_attention: Norm,
    after_all: Norm,
}

/// Reads the parts of the file in their order. The file is a part of the program, so it is never damaged.
struct Reader(&'static [u8]);

impl Reader {
    fn floats(&mut self, count: usize) -> Vec<f32> {
        let (floats, rest) = self.0.split_at(count * 4);
        self.0 = rest;
        floats.as_chunks().0.iter().map(|bytes| f32::from_le_bytes(*bytes)).collect()
    }

    fn matrix(&mut self, rows: usize, columns: usize) -> Matrix {
        let scales = self.floats(rows);
        let (weights, rest) = self.0.split_at(rows * columns);
        self.0 = rest;
        Matrix { scales, weights, columns }
    }

    fn dense(&mut self, rows: usize, columns: usize) -> Dense {
        Dense { matrix: self.matrix(rows, columns), bias: self.floats(rows) }
    }

    fn norm(&mut self) -> Norm {
        Norm { scale: self.floats(WIDTH), bias: self.floats(WIDTH) }
    }

    fn layer(&mut self) -> Layer {
        Layer {
            query: self.dense(WIDTH, WIDTH),
            key: self.dense(WIDTH, WIDTH),
            value: self.dense(WIDTH, WIDTH),
            joined: self.dense(WIDTH, WIDTH),
            up: self.dense(WIDE, WIDTH),
            down: self.dense(WIDTH, WIDE),
            after_attention: self.norm(),
            after_all: self.norm(),
        }
    }
}

impl Model {
    /// Reads the model. After it, the file has the vocabulary.
    pub fn read(file: &'static [u8]) -> (Self, &'static str) {
        let mut file = Reader(file);
        let model = Self {
            words: file.matrix(WORDS, WIDTH),
            positions: file.matrix(POSITIONS, WIDTH),
            kind: file.floats(WIDTH),
            norm: file.norm(),
            layers: (0..LAYERS).map(|_| file.layer()).collect(),
        };
        (model, str::from_utf8(file.0).unwrap_or_default())
    }

    /// The mean of the numbers of all tokens, with the length 1.
    pub fn meaning(&self, tokens: &[u16]) -> Vec<f32> {
        let mut all = Vec::with_capacity(tokens.len() * WIDTH);
        for (position, token) in tokens.iter().enumerate() {
            let word = self.words.row(usize::from(*token));
            let numbers = word.zip(self.positions.row(position)).zip(&self.kind);
            all.extend(numbers.map(|((word, position), kind)| word + position + kind));
        }
        self.norm.apply(&mut all);
        for layer in &self.layers {
            layer.apply(&mut all);
        }
        let mut sum = vec![0.0; WIDTH];
        for token in all.as_chunks::<WIDTH>().0 {
            add(&mut sum, token);
        }
        let length = dot(&sum, &sum).sqrt();
        sum.iter().map(|number| number / length).collect()
    }
}

impl Layer {
    fn apply(&self, all: &mut [f32]) {
        let attention = self.joined.apply(&self.attention(all));
        add(all, &attention);
        self.after_attention.apply(all);
        let mut wide = self.up.apply(all);
        wide.iter_mut().for_each(|number| *number = gelu(*number));
        add(all, &self.down.apply(&wide));
        self.after_all.apply(all);
    }

    /// Each token takes from the others what its question asks for, for each head alone.
    fn attention(&self, all: &[f32]) -> Vec<f32> {
        let (queries, keys, values) =
            (self.query.apply(all), self.key.apply(all), self.value.apply(all));
        let part = |all: &[f32], token: usize, head: usize| -> [f32; HEAD] {
            let from = token * WIDTH + head * HEAD;
            all[from..from + HEAD].try_into().unwrap_or([0.0; HEAD])
        };
        let mut out = vec![0.0; all.len()];
        let tokens = all.len() / WIDTH;
        let mut shares = vec![0.0_f32; tokens];
        for (i, out) in out.as_chunks_mut::<HEAD>().0.iter_mut().enumerate() {
            let (token, head) = (i / HEADS, i % HEADS);
            let query = part(&queries, token, head);
            for (other, share) in shares.iter_mut().enumerate() {
                *share = dot(&query, &part(&keys, other, head)) / (HEAD as f32).sqrt();
            }
            let most = shares.iter().copied().fold(f32::MIN, f32::max);
            shares.iter_mut().for_each(|share| *share = (*share - most).exp());
            let sum: f32 = shares.iter().sum();
            for (other, share) in shares.iter().enumerate() {
                let share = share / sum;
                for (to, value) in out.iter_mut().zip(part(&values, other, head)) {
                    *to += share * value;
                }
            }
        }
        out
    }
}

impl Matrix {
    fn row(&self, row: usize) -> impl Iterator<Item = f32> {
        let scale = self.scales[row];
        let weights = &self.weights[row * self.columns..][..self.columns];
        weights.iter().map(move |weight| f32::from(weight.cast_signed()) * scale)
    }
}

impl Dense {
    /// The product with the numbers of each token.
    fn apply(&self, all: &[f32]) -> Vec<f32> {
        let Matrix { scales, weights, columns } = &self.matrix;
        let rows = scales.len();
        let mut steps = Vec::with_capacity(all.len() / columns);
        let mut small = Vec::with_capacity(all.len());
        for token in all.chunks_exact(*columns) {
            let most = token.iter().fold(f32::MIN_POSITIVE, |most, number| most.max(number.abs()));
            let to_small = LARGEST / most;
            steps.push(most / LARGEST);
            small.extend(token.iter().map(|number| (number * to_small) as i16));
        }
        let mut out = vec![0.0; steps.len() * rows];
        let mut row = vec![0; *columns];
        for (i, from) in weights.chunks_exact(*columns).enumerate() {
            for (to, weight) in row.iter_mut().zip(from) {
                *to = i16::from(weight.cast_signed());
            }
            for (token, (numbers, step)) in small.chunks_exact(*columns).zip(&steps).enumerate() {
                let sum = whole_dot(&row, numbers) as f32;
                out[token * rows + i] = sum * step * scales[i] + self.bias[i];
            }
        }
        out
    }
}

impl Norm {
    fn apply(&self, all: &mut [f32]) {
        for token in all.as_chunks_mut::<WIDTH>().0 {
            let mean = token.iter().sum::<f32>() / WIDTH as f32;
            let square = token.iter().map(|number| (number - mean).powi(2)).sum::<f32>();
            let deviation = (square / WIDTH as f32 + 1e-12).sqrt();
            for ((number, scale), bias) in token.iter_mut().zip(&self.scale).zip(&self.bias) {
                *number = (*number - mean) / deviation * scale + bias;
            }
        }
    }
}

fn add(to: &mut [f32], numbers: &[f32]) {
    to.iter_mut().zip(numbers).for_each(|(to, number)| *to += number);
}

fn dot(a: &[f32], b: &[f32]) -> f32 {
    let mut sums = [0.0_f32; 16];
    // Sums side by side let the compiler use the vector unit of the processor.
    for (a, b) in a.as_chunks::<16>().0.iter().zip(b.as_chunks::<16>().0) {
        for i in 0..16 {
            sums[i] += a[i] * b[i];
        }
    }
    sums.iter().sum()
}

/// See [`LARGEST`]: the sums always have a place. A check of each step, or another form of this loop, would
/// keep the compiler from the instruction for it, and need three times as long.
fn whole_dot(a: &[i16], b: &[i16]) -> i32 {
    let mut sums = [0_i32; 8];
    for (a, b) in a.as_chunks::<8>().0.iter().zip(b.as_chunks::<8>().0) {
        for i in 0..8 {
            sums[i] = sums[i].wrapping_add(i32::from(a[i]) * i32::from(b[i]));
        }
    }
    sums.into_iter().fold(0, i32::wrapping_add)
}

/// The curve between the two steps, with the error function of Abramowitz and Stegun 7.1.26. Its error is
/// at most 1.5e-7.
fn gelu(x: f32) -> f32 {
    let z = x.abs() / std::f32::consts::SQRT_2;
    let t = 1.0 / (1.0 + 0.327_591_1 * z);
    let sum = ((((1.061_405_4 * t - 1.453_152_1) * t + 1.421_413_8) * t - 0.284_496_72) * t
        + 0.254_829_6)
        * t;
    let erf = (1.0 - sum * (-z * z).exp()).copysign(x);
    0.5 * x * (1.0 + erf)
}
