-- =============================================================================
-- Loco API 统一认证与多租户架构 Schema (PostgreSQL 18+)
-- 对应迁移文件: migration/src/m20220101_000001_users.rs
-- 架构特性: Better Auth 精简核心体系、多租户 RBAC、TOTP 2FA、OAuth2、PG 原生 UUIDv7/TEXT/JSONB
-- =============================================================================

-- -----------------------------------------------------------------------------
-- 1. 用户核心档案表 ("user")
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS "user" (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    name TEXT NOT NULL,
    email TEXT NOT NULL,
    email_verified BOOLEAN NOT NULL DEFAULT false,
    image TEXT,
    role TEXT NOT NULL DEFAULT 'user',
    banned BOOLEAN NOT NULL DEFAULT false,
    ban_reason TEXT,
    ban_expires TIMESTAMPTZ,
    two_factor_enabled BOOLEAN NOT NULL DEFAULT false,
    last_login_method TEXT,
    last_login_at TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    deleted_at TIMESTAMPTZ,
    CONSTRAINT check_user_lengths CHECK (
        char_length(name) <= 100
        AND char_length(email) <= 255
        AND char_length(role) <= 50
    )
);

-- "user" 表索引
CREATE UNIQUE INDEX IF NOT EXISTS idx_user_email ON "user" (LOWER(email)) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_user_role ON "user" (role) WHERE deleted_at IS NULL;
CREATE INDEX IF NOT EXISTS idx_user_active ON "user" (created_at) WHERE deleted_at IS NULL AND banned = false;
CREATE INDEX IF NOT EXISTS idx_user_deleted_at ON "user" (deleted_at) WHERE deleted_at IS NOT NULL;

COMMENT ON TABLE "user" IS '系统用户基础档案与认证状态表';
COMMENT ON COLUMN "user".id IS '用户全局唯一标识 (PostgreSQL 原生 UUIDv7)';
COMMENT ON COLUMN "user".email IS '用户登录邮箱（有效用户小写唯一）';
COMMENT ON COLUMN "user".role IS '系统全局角色 (如 user, admin)';
COMMENT ON COLUMN "user".banned IS '是否处于封禁状态';
COMMENT ON COLUMN "user".deleted_at IS '软删除标记时间戳';

-- -----------------------------------------------------------------------------
-- 2. 账号凭据与第三方 OAuth 关联表 ("account")
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS account (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    user_id UUID NOT NULL,
    account_id TEXT NOT NULL,
    provider_id TEXT NOT NULL,
    password TEXT,
    access_token TEXT,
    refresh_token TEXT,
    id_token TEXT,
    access_token_expires_at TIMESTAMPTZ,
    refresh_token_expires_at TIMESTAMPTZ,
    scope TEXT,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT check_account_provider_length CHECK (char_length(provider_id) <= 50),
    CONSTRAINT fk_account_user_id FOREIGN KEY (user_id) REFERENCES "user"(id) ON DELETE CASCADE
);

-- account 表索引
CREATE INDEX IF NOT EXISTS idx_account_user_id ON account (user_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_account_provider_account ON account (provider_id, account_id);

COMMENT ON TABLE account IS '用户密码与第三方 OAuth2 提供方关联凭据表';
COMMENT ON COLUMN account.id IS '凭据记录唯一标识 (UUIDv7)';
COMMENT ON COLUMN account.user_id IS '所属用户 ID';
COMMENT ON COLUMN account.provider_id IS '提供商标识 (如 credential, github, google)';
COMMENT ON COLUMN account.account_id IS '提供商侧的用户唯一标识/主键';

-- -----------------------------------------------------------------------------
-- 3. 多租户组织与工作空间表 ("organization")
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS organization (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    name TEXT NOT NULL,
    slug TEXT NOT NULL,
    logo TEXT,
    metadata JSONB,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT check_organization_lengths CHECK (char_length(name) <= 100 AND char_length(slug) <= 100),
    CONSTRAINT check_organization_metadata_object CHECK (metadata IS NULL OR jsonb_typeof(metadata) = 'object')
);

-- organization 表索引
CREATE UNIQUE INDEX IF NOT EXISTS idx_organization_slug ON organization (LOWER(slug));

COMMENT ON TABLE organization IS '多租户组织/团队与工作空间表';
COMMENT ON COLUMN organization.id IS '组织唯一标识 (UUIDv7)';
COMMENT ON COLUMN organization.slug IS '组织短标识 (唯一路径别名)';
COMMENT ON COLUMN organization.metadata IS '组织扩展元数据 (JSONB 对象)';

-- -----------------------------------------------------------------------------
-- 4. 组织成员关联关系表 ("member")
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS member (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    organization_id UUID NOT NULL,
    user_id UUID NOT NULL,
    role TEXT NOT NULL DEFAULT 'member',
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT check_member_role CHECK (role IN ('owner', 'admin', 'member')),
    CONSTRAINT fk_member_organization_id FOREIGN KEY (organization_id) REFERENCES organization(id) ON DELETE CASCADE,
    CONSTRAINT fk_member_user_id FOREIGN KEY (user_id) REFERENCES "user"(id) ON DELETE CASCADE
);

-- member 表索引（idx_member_org_user 联合唯一索引已按最左前缀覆盖 organization_id 单列查询）
CREATE UNIQUE INDEX IF NOT EXISTS idx_member_org_user ON member (organization_id, user_id);
CREATE INDEX IF NOT EXISTS idx_member_user_id ON member (user_id);

COMMENT ON TABLE member IS '组织与用户多对多归属关联表 (含租户内角色)';
COMMENT ON COLUMN member.id IS '成员记录唯一标识 (UUIDv7)';
COMMENT ON COLUMN member.role IS '租户内角色 (owner, admin, member)';

-- -----------------------------------------------------------------------------
-- 5. 组织成员邀请表 ("invitation")
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS invitation (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    organization_id UUID NOT NULL,
    email TEXT NOT NULL,
    role TEXT NOT NULL DEFAULT 'member',
    status TEXT NOT NULL DEFAULT 'pending',
    expires_at TIMESTAMPTZ NOT NULL,
    inviter_id UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT check_invitation_role CHECK (role IN ('owner', 'admin', 'member')),
    CONSTRAINT check_invitation_status CHECK (status IN ('pending', 'accepted', 'rejected', 'canceled')),
    CONSTRAINT check_invitation_email_length CHECK (char_length(email) <= 255),
    CONSTRAINT fk_invitation_organization_id FOREIGN KEY (organization_id) REFERENCES organization(id) ON DELETE CASCADE,
    CONSTRAINT fk_invitation_inviter_id FOREIGN KEY (inviter_id) REFERENCES "user"(id) ON DELETE SET NULL
);

-- invitation 表索引
CREATE UNIQUE INDEX IF NOT EXISTS idx_invitation_org_email_pending ON invitation (organization_id, LOWER(email)) WHERE status = 'pending';
CREATE INDEX IF NOT EXISTS idx_invitation_org_status ON invitation (organization_id, status);
CREATE INDEX IF NOT EXISTS idx_invitation_email ON invitation (LOWER(email));
CREATE INDEX IF NOT EXISTS idx_invitation_inviter_id ON invitation (inviter_id);
CREATE INDEX IF NOT EXISTS idx_invitation_expires_at ON invitation (expires_at);

COMMENT ON TABLE invitation IS '团队成员加入邀请与审核记录表';
COMMENT ON COLUMN invitation.id IS '邀请记录唯一标识 (UUIDv7)';
COMMENT ON COLUMN invitation.status IS '邀请状态 (pending, accepted, rejected, canceled)';

-- -----------------------------------------------------------------------------
-- 6. 持久化会话管理表 ("session")
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS session (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    user_id UUID NOT NULL,
    token TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    ip_address TEXT,
    user_agent TEXT,
    active_organization_id UUID,
    impersonated_by UUID,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT check_session_ip_length CHECK (ip_address IS NULL OR char_length(ip_address) <= 45),
    CONSTRAINT fk_session_user_id FOREIGN KEY (user_id) REFERENCES "user"(id) ON DELETE CASCADE,
    CONSTRAINT fk_session_active_organization_id FOREIGN KEY (active_organization_id) REFERENCES organization(id) ON DELETE SET NULL,
    CONSTRAINT fk_session_impersonated_by FOREIGN KEY (impersonated_by) REFERENCES "user"(id) ON DELETE SET NULL
) WITH (fillfactor = 90);

-- session 表索引（稀疏可空外键使用部分索引减小索引体积）
CREATE INDEX IF NOT EXISTS idx_session_user_id ON session (user_id);
CREATE UNIQUE INDEX IF NOT EXISTS idx_session_token ON session (token);
CREATE INDEX IF NOT EXISTS idx_session_expires_at ON session (expires_at);
CREATE INDEX IF NOT EXISTS idx_session_active_organization_id ON session (active_organization_id) WHERE active_organization_id IS NOT NULL;
CREATE INDEX IF NOT EXISTS idx_session_impersonated_by ON session (impersonated_by) WHERE impersonated_by IS NOT NULL;

COMMENT ON TABLE session IS '用户在线登录会话、模拟身份与当前活跃租户记录表';
COMMENT ON COLUMN session.id IS '会话唯一标识 (UUIDv7)';
COMMENT ON COLUMN session.ip_address IS '客户端 IP 地址文本（兼容代理透传，限长 45）';
COMMENT ON COLUMN session.active_organization_id IS '当前会话激活的组织 ID';
COMMENT ON COLUMN session.impersonated_by IS '发起模拟登录的管理员用户 ID';

-- -----------------------------------------------------------------------------
-- 7. 验证凭据与一次性口令表 ("verification")
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS verification (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    identifier TEXT NOT NULL,
    value TEXT NOT NULL,
    expires_at TIMESTAMPTZ NOT NULL,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP
);

-- verification 表索引（text_pattern_ops 支撑前导 LIKE 'prefix%' 与等值查询）
CREATE INDEX IF NOT EXISTS idx_verification_identifier_prefix ON verification (identifier text_pattern_ops);
CREATE INDEX IF NOT EXISTS idx_verification_identifier_value ON verification (identifier, value);
CREATE INDEX IF NOT EXISTS idx_verification_expires_at ON verification (expires_at);

COMMENT ON TABLE verification IS '一次性验证码凭据表 (邮箱 OTP、密码重置、OAuth State、2FA Challenge)';
COMMENT ON COLUMN verification.id IS '验证凭据唯一标识 (UUIDv7)';

-- -----------------------------------------------------------------------------
-- 8. TOTP 二步验证配置表 ("two_factor")
-- -----------------------------------------------------------------------------
CREATE TABLE IF NOT EXISTS two_factor (
    id UUID PRIMARY KEY DEFAULT uuidv7(),
    user_id UUID NOT NULL,
    secret TEXT NOT NULL,
    backup_codes JSONB NOT NULL DEFAULT '[]'::jsonb,
    verified BOOLEAN NOT NULL DEFAULT false,
    failed_verification_count INTEGER NOT NULL DEFAULT 0,
    locked_until TIMESTAMPTZ,
    created_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    updated_at TIMESTAMPTZ NOT NULL DEFAULT CURRENT_TIMESTAMP,
    CONSTRAINT check_two_factor_backup_codes_array CHECK (jsonb_typeof(backup_codes) = 'array'),
    CONSTRAINT check_two_factor_failed_count CHECK (failed_verification_count >= 0),
    CONSTRAINT fk_two_factor_user_id FOREIGN KEY (user_id) REFERENCES "user"(id) ON DELETE CASCADE
);

-- two_factor 表索引
CREATE UNIQUE INDEX IF NOT EXISTS idx_two_factor_user_id ON two_factor (user_id);

COMMENT ON TABLE two_factor IS '用户 TOTP 二步验证密钥、状态与恢复备用码表';
COMMENT ON COLUMN two_factor.id IS '2FA 配置唯一标识 (UUIDv7)';
COMMENT ON COLUMN two_factor.backup_codes IS '哈希后的备用恢复码列表 (JSONB 数组)';
