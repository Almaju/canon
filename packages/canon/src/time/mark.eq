Now <- wasi.clocks.monotonic-clock

Mark = Int

MonotonicClock => Mark {
    F = MonotonicClock -> Now
}
