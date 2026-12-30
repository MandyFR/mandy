//! How the game runs, in numbers: how long its frames take, and what they cost the PC.

/// The numbers, as far as they are known.
#[derive(Clone, Default, Debug)]
pub(super) struct Figures {
    /// How long a frame took on average in the last second (milliseconds, as all of them here).
    pub(super) frame: Option<f32>,
    /// The last frames, one after the other.
    pub(super) last: Vec<f32>,
    /// The longest of the last minute.
    pub(super) longest: Option<f32>,
    /// How busy the graphics card is (percent), and its memory: what the game has of it, and what it may have.
    pub(super) card: Option<f32>,
    pub(super) card_memory: Option<[u64; 2]>,
    /// How busy the processor is: with the game, with everything.
    pub(super) processor: Option<[f32; 2]>,
    /// Ordinary memory: what the game has, and what is free.
    pub(super) memory: Option<[u64; 2]>,
    /// Pipelines that are being made.
    pub(super) waiting: u64,
}

/// So many of the last frames are kept: ten seconds of them at 250 a second, which the curve shows.
const LAST: usize = 2500;

impl Figures {
    /// What the times of the last minute's frames say, the oldest first.
    pub(super) fn of_frames(times: &[f32]) -> Figures {
        let mut second = 0.0;
        let recent = times.iter().rev().take_while(|&&t| {
            let within = second < 1000.0;
            second += t;
            within
        });
        let recent: Vec<_> = recent.copied().collect();
        let mean = |of: &[f32]| of.iter().sum::<f32>() / of.len() as f32;
        Figures {
            frame: (!recent.is_empty()).then(|| mean(&recent)),
            last: times[times.len().saturating_sub(LAST)..].to_vec(),
            longest: times.iter().copied().reduce(f32::max),
            ..Figures::default()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_second_and_the_last_frames_of_a_minute() {
        // A minute of sixty a second, of which one frame is late, then a second of a hundred.
        let mut times = vec![1000.0 / 60.0; 3600];
        times[1800] = 90.0;
        times.extend([10.0; 100]);
        let f = Figures::of_frames(&times);
        assert_eq!((f.frame, f.last.len()), (Some(10.0), LAST));
        assert!(f.last.contains(&90.0) && f.last.ends_with(&[10.0; 100]));
        // One frame longer than a second is the last second's; and before the first there is nothing.
        assert_eq!(Figures::of_frames(&[5.0, 2000.0]).frame, Some(2000.0));
        let none = Figures::of_frames(&[]);
        assert!(none.frame.is_none() && none.last.is_empty());
    }
}
