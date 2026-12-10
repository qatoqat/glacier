//! The second level of the F3 stats: what drawing the frames took. Shared with the web version
//! (web/page).

/// What happened in the session's last full second.
pub struct Detail<'a> {
    pub second: seaweed_embed::Second,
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
        let s = &self.second;
        let gpu = self.gpu.map_or("GPU % unknown".to_owned(), |gpu| format!("GPU {gpu:.0}%"));
        let frames = f64::from(s.frames.max(1));
        let share = s.redrawn / frames * 100.0;
        let draw_ms = s.render_time.as_secs_f64() * 1000.0 / frames;
        let tick_ms = s.tick_time.as_secs_f64() * 1000.0 / f64::from(s.ticks.max(1));
        let (width, height) = self.size;
        let scale = if self.scale > 1.0 { format!(" ({}x)", self.scale) } else { String::new() };
        let on = if s.on_gpu { "GPU" } else { "CPU" };
        format!(
            "{gpu}\nframes/s {}, {share:.0}% of the window each, {draw_ms:.1} ms on the {on}\nticks/s {}, {tick_ms:.1} ms each\nlongest frame {:.0} ms\n{width} x {height}{scale}\n{}",
            s.frames, s.ticks, self.longest, self.renderer
        )
    }
}
