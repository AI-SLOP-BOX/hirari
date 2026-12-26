

    #[test]
    fn parse_audio_routes_rejects_non_arrays_and_malformed_payloads() {
        use super::parse_audio_routes;
        assert!(parse_audio_routes("not json").is_err());
        assert!(parse_audio_routes(r#"{"routes":[]}"#).is_err());
        assert!(parse_audio_routes("[]").expect("[] must parse").is_empty());
        let routes =
            parse_audio_routes(r#"[{"send":true,"gain":0.5}]"#).expect("fixture must parse");
        assert_eq!(routes.len(), 1);
        assert_eq!(routes[0]["send"], true);
    }
