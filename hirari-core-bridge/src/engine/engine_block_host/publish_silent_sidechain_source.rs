

impl FreezePlayback<'_> {


    fn publish_silent_sidechain_source(&self, source_id: u32, frames: u32) {
        let silent = vec![0.0f32; frames as usize];
        self.publish_sidechain_source(
            source_id,
            frames,
            &silent,
            &silent,
            &silent,
            &silent,
            &silent,
            &silent,
        );
    }


}
