//! The second level of the F3 stats: what the frames made the graphics card do. Shared with the
//! web version (web/page).

/// What happened since the last lines, `seconds` ago.
pub struct Detail<'a> {
    pub seconds: f64,
    /// `damage::stats`, now and then.
    pub redraws: [u64; 5],
    pub before: [u64; 5],
    /// The share of the time (percent) the graphics card worked for this program, if known.
    pub gpu: Option<f64>,
    /// The longest time between two frames (ms).
    pub longest: f64,
    /// The size of what the movie is drawn into, and how much larger than the window that is.
    pub size: (u32, u32),
    pub scale: f64,
    pub renderer: &'a str,
}

impl Detail<'_> {
    pub fn lines(&self) -> String {
        let [whole, part, none, share, _] = std::array::from_fn(|i| self.redraws[i].saturating_sub(self.before[i]) as f64 / self.seconds);
        let gpu = self.gpu.map_or("GPU not known here".to_owned(), |gpu| format!("GPU {gpu:.0}%"));
        // `share` is in thousandths of the frame, of all parts together.
        let area = if part > 0.0 { share / part / 10.0 } else { 0.0 };
        let (width, height) = self.size;
        let scale = if self.scale > 1.0 { format!(" ({}x)", self.scale) } else { String::new() };
        let why = ruffle_render_wgpu::damage::why_whole();
        let hidden = match ruffle_render_wgpu::damage::hidden() {
            0 => String::new(),
            n => format!("\nhidden things skipped: {n}"),
        };
        let why = if why.is_empty() { why } else { format!("\nwhole for {why}") };
        format!(
            "{gpu}\nredraws/s: {whole:.0} whole, {part:.0} small ({area:.0}% each), {none:.0} not needed{why}{hidden}\nlongest frame {:.0} ms\n{width} x {height}{scale}\n{}",
            self.longest, self.renderer
        )
    }
}
