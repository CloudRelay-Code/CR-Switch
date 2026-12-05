-- Test fixture. Apply to the empty upstream-4.0.46-v30.sql fixture before inserting any rows.
-- Build the five tables as they existed before their columns were added by schema.rs migrations.
-- The original column order, quoting and whitespace are part of the SQLite schema fingerprint.

DROP TABLE mcp_servers;
CREATE TABLE mcp_servers (
            id TEXT PRIMARY KEY, name TEXT NOT NULL, server_config TEXT NOT NULL,
            description TEXT, homepage TEXT, docs TEXT, tags TEXT NOT NULL DEFAULT '[]',
            enabled_claude BOOLEAN NOT NULL DEFAULT 0, enabled_codex BOOLEAN NOT NULL DEFAULT 0,
            enabled_gemini BOOLEAN NOT NULL DEFAULT 0, enabled_opencode BOOLEAN NOT NULL DEFAULT 0,
            enabled_hermes BOOLEAN NOT NULL DEFAULT 0
        );
ALTER TABLE mcp_servers ADD COLUMN "enabled_grokbuild" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_mcode" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_pi" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_agy" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_kimi" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_omp" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_dsh" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_copilot" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_workbuddy" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_codebuddy" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE mcp_servers ADD COLUMN "enabled_zcode" BOOLEAN NOT NULL DEFAULT 0;

DROP TABLE skills;
CREATE TABLE skills (
            id TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            description TEXT,
            directory TEXT NOT NULL,
            repo_owner TEXT,
            repo_name TEXT,
            repo_branch TEXT DEFAULT 'main',
            readme_url TEXT,
            enabled_claude BOOLEAN NOT NULL DEFAULT 0,
            enabled_codex BOOLEAN NOT NULL DEFAULT 0,
            enabled_gemini BOOLEAN NOT NULL DEFAULT 0,
            enabled_opencode BOOLEAN NOT NULL DEFAULT 0,
            enabled_hermes BOOLEAN NOT NULL DEFAULT 0,
            installed_at INTEGER NOT NULL DEFAULT 0,
            content_hash TEXT,
            updated_at INTEGER NOT NULL DEFAULT 0
        );
ALTER TABLE skills ADD COLUMN "enabled_grokbuild" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE skills ADD COLUMN "enabled_mcode" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE skills ADD COLUMN "enabled_agy" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE skills ADD COLUMN "enabled_kimi" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE skills ADD COLUMN "enabled_dsh" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE skills ADD COLUMN "enabled_copilot" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE skills ADD COLUMN "enabled_workbuddy" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE skills ADD COLUMN "repo_host" TEXT;
ALTER TABLE skills ADD COLUMN "enabled_codebuddy" BOOLEAN NOT NULL DEFAULT 0;
ALTER TABLE skills ADD COLUMN "enabled_zcode" BOOLEAN NOT NULL DEFAULT 0;

DROP TABLE proxy_request_logs;
CREATE TABLE proxy_request_logs (
            request_id TEXT PRIMARY KEY, provider_id TEXT NOT NULL, app_type TEXT NOT NULL, model TEXT NOT NULL,
            request_model TEXT,
            pricing_model TEXT,
            input_tokens INTEGER NOT NULL DEFAULT 0, output_tokens INTEGER NOT NULL DEFAULT 0,
            cache_read_tokens INTEGER NOT NULL DEFAULT 0, cache_creation_tokens INTEGER NOT NULL DEFAULT 0,
            input_cost_usd TEXT NOT NULL DEFAULT '0', output_cost_usd TEXT NOT NULL DEFAULT '0',
            cache_read_cost_usd TEXT NOT NULL DEFAULT '0', cache_creation_cost_usd TEXT NOT NULL DEFAULT '0',
            total_cost_usd TEXT NOT NULL DEFAULT '0', latency_ms INTEGER NOT NULL, first_token_ms INTEGER,
            duration_ms INTEGER, status_code INTEGER NOT NULL, error_message TEXT, session_id TEXT,
            provider_type TEXT, is_streaming INTEGER NOT NULL DEFAULT 0,
            cost_multiplier TEXT NOT NULL DEFAULT '1.0', created_at INTEGER NOT NULL,
            data_source TEXT NOT NULL DEFAULT 'proxy'
        );
ALTER TABLE proxy_request_logs ADD COLUMN "input_token_semantics" INTEGER NOT NULL DEFAULT 0;
CREATE INDEX idx_request_logs_app_created_at
                 ON proxy_request_logs(app_type, created_at DESC);
CREATE INDEX idx_request_logs_created_at ON proxy_request_logs(created_at);
CREATE INDEX idx_request_logs_dedup_lookup_expr
             ON proxy_request_logs(app_type, COALESCE(data_source, 'proxy'), input_tokens,
                                   output_tokens, cache_read_tokens, created_at,
                                   cache_creation_tokens);
CREATE INDEX idx_request_logs_model ON proxy_request_logs(model);
CREATE INDEX idx_request_logs_provider ON proxy_request_logs(provider_id, app_type);
CREATE INDEX idx_request_logs_session ON proxy_request_logs(session_id);
CREATE INDEX idx_request_logs_status ON proxy_request_logs(status_code);

DROP TABLE session_log_sync;
CREATE TABLE session_log_sync (
                file_path TEXT PRIMARY KEY,
                last_modified INTEGER NOT NULL,
                last_line_offset INTEGER NOT NULL DEFAULT 0,
                last_synced_at INTEGER NOT NULL
            );
ALTER TABLE session_log_sync ADD COLUMN "last_byte_offset" INTEGER;
ALTER TABLE session_log_sync ADD COLUMN "last_tail_fingerprint" INTEGER;
ALTER TABLE session_log_sync ADD COLUMN "parser_state" TEXT;

DROP TABLE skill_repos;
CREATE TABLE skill_repos (
            owner TEXT NOT NULL, name TEXT NOT NULL, branch TEXT NOT NULL DEFAULT 'main',
            enabled BOOLEAN NOT NULL DEFAULT 1, PRIMARY KEY (owner, name)
        );
ALTER TABLE skill_repos ADD COLUMN "host" TEXT NOT NULL DEFAULT 'github.com';
