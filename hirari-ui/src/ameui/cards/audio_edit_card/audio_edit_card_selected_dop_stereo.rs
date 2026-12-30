{
    let mono = add_dop_step("DOP +MONO", "audioedit.dop.add_mono", "mono", 0.0);
    let width_half = add_dop_step(
        "DOP +WIDTH 0.5",
        "audioedit.dop.add_width_half",
        "stereo_width",
        0.5,
    );
    let width_wide = add_dop_step(
        "DOP +WIDTH 1.5",
        "audioedit.dop.add_width_wide",
        "stereo_width",
        1.5,
    );
    (mono, width_half, width_wide)
}
