{
    let half = add_dop_step(
        "DOP +STR x0.5",
        "audioedit.dop.add_stretch_half",
        "time_stretch",
        0.5,
    );
    let double = add_dop_step(
        "DOP +STR x2",
        "audioedit.dop.add_stretch_double",
        "time_stretch",
        2.0,
    );
    (half, double)
}
