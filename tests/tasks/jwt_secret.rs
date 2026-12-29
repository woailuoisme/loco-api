use loco_rs::{task, testing::prelude::*};
use locos::app::App;

use loco_rs::boot::run_task;
use serial_test::serial;

#[tokio::test]
#[serial]
async fn test_can_run_jwt_secret() {
    let boot = boot_test::<App>().await.unwrap();
    let temp_env = std::env::temp_dir().join(format!("locos_test_jwt_{}.env", std::process::id()));
    std::fs::write(&temp_env, "APP_ENV=test\nJWT_SECRET=old_secret\n").unwrap();

    let vars = task::Vars::from_cli_args(vec![("path".to_string(), temp_env.to_string_lossy().into_owned())]);
    run_task::<App>(&boot.app_context, Some(&"jwt:secret".to_string()), &vars)
        .await
        .unwrap();

    let updated = std::fs::read_to_string(&temp_env).unwrap();
    assert!(updated.contains("APP_ENV=test"));
    assert!(!updated.contains("JWT_SECRET=old_secret"));
    assert!(updated.contains("JWT_SECRET="));
    let _ = std::fs::remove_file(&temp_env);
}
