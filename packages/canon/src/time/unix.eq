Now <- wasi.clocks.system-clock

Unix = Int

SystemClock => Unix {
    F = @Now -> Unix
    @Now = SystemClock -> Now.Instant.Seconds
}
