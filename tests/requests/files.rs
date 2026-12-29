use loco_rs::testing::prelude::*;
use locos::app::App;

#[tokio::test]
#[serial_test::serial]
async fn file_download_requires_authentication() {
    request::<App, _, _>(|request, _ctx| async move {
        let res = request.get("/v1/files/uploads/non_existent.txt").await;
        res.assert_status(axum::http::StatusCode::UNAUTHORIZED);
    })
    .await;
}

#[tokio::test]
#[serial_test::serial]
async fn can_get_file_not_found() {
    request::<App, _, _>(|request, ctx| async move {
        let auth = super::prepare_data::init_user_login_unique(&request, &ctx).await;
        let res = request
            .get("/v1/files/uploads/non_existent.txt")
            .add_header(axum::http::header::AUTHORIZATION, format!("Bearer {}", auth.token))
            .await;
        res.assert_status(axum::http::StatusCode::NOT_FOUND);
    })
    .await;
}

#[tokio::test]
#[serial_test::serial]
async fn file_upload_rejects_dangerous_extensions() {
    use axum_test::multipart::{MultipartForm, Part};

    request::<App, _, _>(|request, ctx| async move {
        let auth = super::prepare_data::init_user_login_unique(&request, &ctx).await;
        let form = MultipartForm::new().add_part(
            "file",
            Part::bytes(b"<script>alert(1)</script>".to_vec())
                .file_name("evil.html")
                .mime_type("text/html"),
        );

        let res = request
            .post("/v1/files")
            .add_header(axum::http::header::AUTHORIZATION, format!("Bearer {}", auth.token))
            .multipart(form)
            .await;
        res.assert_status(axum::http::StatusCode::BAD_REQUEST);
    })
    .await;
}

#[tokio::test]
#[serial_test::serial]
async fn file_upload_requires_authentication() {
    request::<App, _, _>(|request, _ctx| async move {
        let res = request.post("/v1/files").await;
        res.assert_status(axum::http::StatusCode::UNAUTHORIZED);
    })
    .await;
}

#[tokio::test]
#[serial_test::serial]
async fn can_upload_image_and_receive_variants() {
    use axum_test::multipart::{MultipartForm, Part};

    request::<App, _, _>(|request, ctx| async move {
        let auth = super::prepare_data::init_user_login_unique(&request, &ctx).await;

        let png_bytes: Vec<u8> = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0];
        let form = MultipartForm::new().add_part(
            "file",
            Part::bytes(png_bytes)
                .file_name("sample_photo.png")
                .mime_type("image/png"),
        );

        let res = request
            .post("/v1/files")
            .add_header(axum::http::header::AUTHORIZATION, format!("Bearer {}", auth.token))
            .multipart(form)
            .await;

        assert_eq!(res.status_code(), axum::http::StatusCode::CREATED);
        let list: Vec<locos::dtos::files::FileUploadResource> = serde_json::from_str(&res.text()).unwrap();
        assert_eq!(list.len(), 1);

        let item = &list[0];
        assert_eq!(item.filename, "sample_photo.png");
        assert!(item.key.starts_with("uploads/"));

        // 验证真实 PNG 魔数才会生成多端优化 variants
        assert!(item.variants.is_some());
        let variants = item.variants.as_ref().unwrap();
        assert_eq!(variants.path, item.key);
        assert!(!variants.url.is_empty());
        assert!(!variants.webp.is_empty());
        assert!(!variants.thumb.is_empty());
        assert!(!variants.cover.is_empty());

        // 伪造 Content-Type 的非图片二进制不应生成 variants
        let spoof_form = MultipartForm::new().add_part(
            "file",
            Part::bytes(b"not_a_real_png".to_vec())
                .file_name("spoof.png")
                .mime_type("image/png"),
        );
        let spoof_res = request
            .post("/v1/files")
            .add_header(axum::http::header::AUTHORIZATION, format!("Bearer {}", auth.token))
            .multipart(spoof_form)
            .await;
        assert_eq!(spoof_res.status_code(), axum::http::StatusCode::CREATED);
        let spoof_list: Vec<locos::dtos::files::FileUploadResource> = serde_json::from_str(&spoof_res.text()).unwrap();
        assert!(spoof_list[0].variants.is_none());
    })
    .await;
}
