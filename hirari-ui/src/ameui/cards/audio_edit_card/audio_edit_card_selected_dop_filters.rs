{
    let hpf = add_dop_step(
        "DOP +HPF 1k",
        "audioedit.dop.add_highpass",
        "high_pass",
        1000.0,
    );
    let lpf = add_dop_step(
        "DOP +LPF 1k",
        "audioedit.dop.add_lowpass",
        "low_pass",
        1000.0,
    );
    let bpf = add_dop_step(
        "DOP +BPF 1k",
        "audioedit.dop.add_bandpass",
        "band_pass",
        1000.0,
    );
    let notch = add_dop_step(
        "DOP +NOTCH 1k",
        "audioedit.dop.add_notch",
        "notch",
        1000.0,
    );
    (hpf, lpf, bpf, notch)
}
