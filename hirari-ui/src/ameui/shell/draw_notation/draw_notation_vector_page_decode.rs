(|| {

    if path_ix != paths.len() {
        return Err("vector export: path/draw count mismatch".to_owned());
    }

    Ok(VectorPageContent {
        content,
        images,
        gs_alphas,
        patterns,
    })

})()
