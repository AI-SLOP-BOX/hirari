                if let Some(plugin_strip) = plugin_strip {
                    if viewport_width >= 1500 {
                        page_views.push(View::HStack(vec![
                            synth_card.grow(1),
                            plugin_strip.frame(Some(420), None),
                        ]));
                    } else {
                        page_views.push(synth_card);
                        page_views.push(plugin_strip);
                    }
                } else {
                    page_views.push(synth_card);
                }
