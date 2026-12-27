# Picplat

Picplat 是一个由 Rust 单二进制托管的现代中文图床。前端采用 React + TypeScript + Vite，后端采用 Axum + Tokio，图片对象使用 AWS S3 协议存储，兼容 AWS S3、MinIO、Cloudflare R2 等服务。

## 架构说明

- `web/src` 是 React 前端。API 调用集中在 `api.ts`，纯函数在 `utils.ts`，上传、图库、主题状态位于 `hooks/`，布局、图库卡片、上传队列、复制菜单和 Lightbox 位于 `components/`。失败上传文件使用浏览器 IndexedDB 保存。
- `src/config.rs` 读取并校验环境配置。
- `src/storage.rs` 封装 AWS SDK S3 客户端、上传和公开链接规则。
- `src/routes.rs` 提供健康检查、上传、图库列表、删除、`/i/{key}` 稳定直链和 `/v/{key}` 图片变体。
- 图库列表使用 S3 `ListObjectsV2` 的 continuation token 扫描对象，并通过不透明游标返回服务端分页。排序模式会先完成全量扫描，再使用带键名兜底的稳定排序，避免“加载更多”时跨页重复或漏项。
- SHA-256 索引对象位于 `_index/sha256/` 私有前缀。上传前通过 S3 `HEAD` 查找已有对象，命中时直接返回原对象信息。原图元数据保存哈希、大小、时间和尺寸，删除时会尝试同步清理索引。
- `/metrics` 提供 Prometheus 文本格式的请求计数和耗时直方图。每个响应包含 `X-Request-ID`，服务端使用 JSON 格式记录请求完成事件。
- Rust 后端托管 `web/dist`，部署时只需要一个 Rust 二进制和构建产物目录。

上传图片会额外生成最长边默认为 640px 的 WebP 缩略图。缩略图不携带原图元数据，图库优先加载缩略图，原图直链仍保持原始格式。原图和缩略图都使用 UUID 路径并设置一年 immutable 缓存，删除原图时会同步删除缩略图。

图片变体使用 `/v/{key}`，默认生成 WebP，也可以通过 `w`、`h`、`q` 和 `f` 指定最大宽高、质量和格式，例如 `/v/2026/12/27/id-photo.png?w=1200&h=900&q=80&f=webp`。`f` 支持 `webp`、`jpeg` 和 `png`，宽高上限为 4096，输出像素上限为约 1677 万，质量范围为 1 到 100。变体会按原图键和规范化参数缓存到 `_variants/` 并使用一年 immutable 缓存。`/i/{key}` 仍是原图直链，也兼容附加这些参数，`thumbnail_url` 继续指向上传时生成的固定缩略图。

## 本地开发

需要 Bun 和 Rust 工具链。

```bash
cp .env.example .env
bun install
bun run dev
cargo run
```

开发前端默认运行在 `http://localhost:5173`，Vite 会代理 `/api`、`/i` 和 `/v` 到 `http://localhost:3000`。没有配置 S3 时，后端仍会启动，`GET /api/health` 返回 `storage_configured: false`，图库和上传接口会返回清晰的 503 JSON 错误。

## 构建与运行

```bash
bun install
bun run build
cargo build --release
./target/release/picplat
```

浏览器访问 `http://localhost:3000`。健康检查为 `GET /api/health`。

## S3 配置步骤

1. 创建一个 S3 兼容存储桶。
2. 为运行服务的身份授予对象列表、写入和删除权限。
3. 设置 `.env` 中的 `S3_BUCKET`、`S3_REGION`、`AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY`。
4. 使用 MinIO、R2 或其他兼容服务时设置 `S3_ENDPOINT`，并按需设置 `S3_PUBLIC_BASE_URL`。
5. 若希望稳定链接使用独立域名，设置 `PUBLIC_BASE_URL`。它会生成 `${PUBLIC_BASE_URL}/i/{key}`。
6. 按需设置 `MAX_UPLOAD_BYTES` 和 `THUMBNAIL_MAX_DIMENSION`。后者有效范围为 64 到 2048。
7. 设置 `ALLOW_NON_IMAGE`、`ALLOW_ANONYMOUS_UPLOAD`。关闭匿名上传后，通过 `X-Upload-Token` 请求头传入 `UPLOAD_TOKEN`。

### 账户、Token 与配额

账户功能默认关闭。保持 `AUTH_ENABLED=false` 或不设置它时，上传、图库和删除继续使用原有开放行为与可选的 `X-Upload-Token`。启用账户功能时，需要在首次启动前设置 `AUTH_ADMIN_USERNAME` 和 `AUTH_ADMIN_PASSWORD`，服务会创建第一个账户并把账户、会话、Token 和审计记录写入 `AUTH_DB_PATH` 指向的本地 SQLite 文件。Docker Compose 默认将该文件放在 `/data` 卷中，因此升级二进制时仍能保留账户状态。

选择本地 SQLite 是为了保持单二进制和零外部数据库依赖。连接使用 WAL、忙等待和进程内互斥，配额预留与释放在事务中完成，单进程并发请求具有一致结果。这个方案适合一个服务实例配一个持久卷，多实例共享同一文件和跨主机故障切换不在本轮范围内。需要多实例时应把账户存储替换为共享数据库，并保留同样的接口抽象。

密码使用 Argon2id 哈希，API Token 使用 SHA-256 哈希，明文 Token 只在创建响应和页面中显示一次。浏览器登录使用 `HttpOnly`、`SameSite=Lax` 会话 Cookie，写操作还需要 CSRF Cookie 和 `X-CSRF-Token`。脚本和移动端可使用 `Authorization: Bearer <token>`，Token 请求不需要浏览器 CSRF 头。登出、Token 创建和吊销、登录成功或失败、上传和删除都会写入审计表，日志中不会保存密码、会话值或 Token 明文。

`USER_QUOTA_BYTES` 和 `USER_QUOTA_FILES` 配置单个账户的容量与文件数上限，设为 `0` 表示不限制。配额计数在 SQLite 事务内预留，上传失败会回滚，删除会释放计数。启用账户后，上传对象使用 `users/<user-id>/` 前缀，图库和删除按账户隔离，`/i/` 原图直链与 `/v/` 变体仍公开，符合图床分享语义。启用账户时不会复用其他账户的 SHA-256 秒传索引，避免跨账户对象推断。

`RATE_LIMIT_LOGIN_PER_MINUTE`、`RATE_LIMIT_UPLOAD_PER_MINUTE` 和 `RATE_LIMIT_API_PER_MINUTE` 是每分钟的进程内滑动窗口限制。登录按来源地址限速，登录后的接口按账户限速。限制超出时返回 HTTP 429 和清晰错误消息。限速状态不写入磁盘，适合单进程单二进制部署，重启后会清空。

示例变量只在 `.env.example` 中提供变量名和空值，项目源码、测试、日志和文档不包含任何凭据。

## Docker

```bash
docker compose up --build
```

`docker-compose.yml` 默认只暴露应用端口，S3 变量仍从宿主机环境或 compose 的 `environment` 注入。不要把密钥写进镜像、仓库或 compose 文件。

## 功能

拖拽、点击选择、剪贴板粘贴、多文件队列上传，最多同时上传 3 个任务，支持进度、取消、失败重试和失败队列持久化。失败项与文件内容保存在浏览器 IndexedDB，刷新页面后仍可重试。图片类型校验和大小限制仍由前后端共同执行。图库支持搜索、排序、瀑布流、详情预览、删除和批量删除。详情页支持直链、WebP 变体、Markdown、HTML `img`、BBCode 复制，并提供深色/浅色模式、响应式布局、键盘可达按钮和 toast 反馈。

## 验证

```bash
bun install
bun run build
bunx tsc --noEmit
cargo fmt -- --check
cargo check
cargo test
```

健康检查会返回版本、存储模式、上传大小限制和缩略图配置。服务统一附加内容类型嗅探保护、CSP、Referrer-Policy 和 Permissions-Policy 响应头。

当前取舍是图库列表和去重索引直接读取 S3，未引入数据库。排序分页需要扫描对象列表来保持稳定语义，大规模对象桶仍可在后续接入专用索引服务。更完整的产品演进记录在 `ROADMAP.md`。
