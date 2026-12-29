use sea_orm_migration::prelude::*;

#[derive(DeriveMigrationName)]
pub struct Migration;

const AUTH_SCHEMA_SQL: &str = include_str!("../schema/pgsql/auth.sql");

#[async_trait::async_trait]
impl MigrationTrait for Migration {
    async fn up(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 以 PostgreSQL 唯一事实源 `migration/schema/pgsql/auth.sql` 建表（全幂等 IF NOT EXISTS），
        // 完整保留显式 CHECK 约束名、部分/函数唯一索引与表/列 COMMENT ON 元数据。
        manager.get_connection().execute_unprepared(AUTH_SCHEMA_SQL).await?;
        Ok(())
    }

    async fn down(&self, manager: &SchemaManager) -> Result<(), DbErr> {
        // 按外键逆序删除，不使用 CASCADE，避免误删后续迁移新增的依赖表。
        let tables = [
            "two_factor",
            "verification",
            "session",
            "invitation",
            "member",
            "organization",
            "account",
            "user",
        ];

        for table in tables {
            manager
                .drop_table(Table::drop().table(Alias::new(table)).if_exists().to_owned())
                .await?;
        }
        Ok(())
    }
}
