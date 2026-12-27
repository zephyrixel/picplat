# Picplat

Picplat 是一个由 Rust 单二进制托管的中英双语图床。前端采用 React + TypeScript + Vite，后端采用 Axum + Tokio，图片对象使用 AWS S3 协议存储，兼容 AWS S3、MinIO、Cloudflare R2 等服务。

## 架构说明

- `web/src` 是 React 前端。API 调用集中在 `api.ts`，纯函数在 `utils.ts`，上传、图库、主题状态位于 `hooks/`，布局、图库卡片、上传队列、复制菜单和 Lightbox 位于 `components/`。失败上传文件使用浏览器 IndexedDB 保存。
- `src/config.rs` 读取并校验环境配置。
- `src/storage.rs` 封装 AWS SDK S3 客户端、上传和公开链接规则。
- `src/routes.rs` 提供健康检查、上传、图库列表、删除、`/i/{key}` 稳定直链和 `/v/{key}` 图片变体。
- 图库列表使用 S3 `ListObjectsV2` 的 continuation token 扫描对象，并通过不透明游标返回服务端分页。排序模式会先完成全量扫描，再使用带键名兜底的稳定排序，避免“加载更多”时跨页重复或漏项。
- SHA-256 索引对象位于 `_index/sha256/` 私有前缀。上传前通过 S3 `HEAD` 查找已有对象，命中时直接返回原对象信息。原图元数据保存哈希、大小、时间和尺寸，删除时会尝试同步清理索引。
- `/metrics` 提供 Prometheus 文本格式的请求计数和耗时直方图。每个响应包含 `X-Request-ID`，服务端使用 JSON 格式记录请求完成事件。
- 相册、标签、文件夹归属和搜索索引存储在独立 SQLite catalog（`CATALOG_DB_PATH`，默认 `./data/picplat-catalog.sqlite`）。媒体表以原图 key 为主键，整理操作只更新元数据，不改 S3 key。FTS5 索引覆盖文件名、原始 key、相册、标签和文件夹，上传、删除、改名、打标签、移动和相册/标签删除都在事务中同步更新。
- Rust 后端托管 `web/dist`，部署时只需要一个 Rust 二进制和构建产物目录。

上传图片会额外生成最长边默认为 640px 的 WebP 缩略图。缩略图不携带原图元数据，图库优先加载缩略图，原图直链仍保持原始格式。默认情况下，原图和缩略图都使用 UUID 路径并设置一年 immutable 缓存，删除原图时会同步删除缩略图。

图片变体使用 `/v/{key}`，默认生成 WebP，也可以通过 `w`、`h`、`q` 和 `f` 指定最大宽高、质量和格式，例如 `/v/2026/12/27/id-photo.png?w=1200&h=900&q=80&f=webp`。`f` 支持 `webp`、`jpeg` 和 `png`，宽高上限为 4096，输出像素上限为约 1677 万，质量范围为 1 到 100。变体会按原图键和规范化参数缓存到 `_variants/` 并默认使用一年 immutable 缓存。`/i/{key}` 仍是原图直链，也兼容附加这些参数，`thumbnail_url` 继续指向上传时生成的固定缩略图。

### 分片上传与后台处理

达到 `MULTIPART_THRESHOLD_BYTES` 的文件使用 S3 原生 multipart upload。浏览器按 `MULTIPART_CHUNK_BYTES` 顺序上传分片，并把 upload ID、已完成分片和 ETag 保存在 `localStorage`。刷新页面后会查询 S3 已有分片并继续，重试只补传缺失分片。取消会调用 abort 清理未完成分片。小文件继续使用 `/api/upload` 的普通 multipart 表单路径。完成分片后仍会重新计算 SHA-256，匿名模式命中已有索引会删除临时对象并返回秒传结果，账户模式继续按账户配额和速率限制隔离。

原图完成写入后，缩略图任务进入 `TRANSCODE_QUEUE_DB_PATH` 指向的 SQLite 队列，后台 worker 会在进程重启后继续处理。失败任务按 `TRANSCODE_MAX_RETRIES` 重试，图库响应中的 `transcode_status` 显示 pending、running、succeeded 或 failed。原图上传响应不会等待缩略图生成，变体仍在首次访问时按需生成并缓存。

### 内容审核钩子

设置 `MODERATION_WEBHOOK_URL` 后，应用发送包含 `event`、对象键、SHA-256、大小、MIME 和尺寸的 JSON 请求。默认异步通知，图片先标记为 `pending`，审核返回 `approved`、`rejected` 或 `pending` 后更新 catalog。待审和拒绝图片不会出现在开放图库，也不能通过 `/i/` 或 `/v/` 访问。账户本人可以在图库元数据中看到审核状态。`MODERATION_SYNC=true` 会在上传请求内等待结果，拒绝会删除对象并回滚配额。审核钩子未配置时状态为 approved，现有行为不变。钩子失败时异步图片保持待审，避免未审核内容公开。

### 水印

水印默认关闭。`WATERMARK_SCOPE` 可设为 `variants`、`direct` 或 `both`，分别作用于变体入口、原图直链返回的派生响应，或两者都作用。可配置文字或 `WATERMARK_IMAGE_PATH` 图片水印、`WATERMARK_POSITION`、`WATERMARK_OPACITY`、`WATERMARK_FONT_SIZE` 和 `WATERMARK_FONT_PATH`。水印只写入响应或 `_variants/`、缩略图派生对象，原图对象始终保持不变。

## 本地开发

需要 Bun 和 Rust 工具链。运行 Playwright 时还需 Node.js，推荐 Node.js 24 LTS。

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

## 安装与离线使用

生产构建通过 `vite-plugin-pwa` 生成 Web App Manifest、注册脚本和 Workbox Service Worker。部署时保留完整的 `web/dist`，由 Picplat 在站点根路径提供服务。首次联网访问请使用 HTTPS 或本机 `http://localhost:3000`，等待页面完成加载和 Service Worker 安装。支持安装的浏览器可通过地址栏或菜单安装 Picplat，iOS 可在 Safari 分享菜单里选择“添加到主屏幕”。开发服务器 `bun run dev` 不注册 Service Worker，可用 `bun run build && cargo run` 验证生产行为。

- Workbox 只预缓存首页、构建后的 JS/CSS、注册脚本、manifest 和本地图标。只有 `/` 与 `/index.html`（含查询串）可导航回退到应用壳。新版本等待旧页面关闭后激活，避免打断上传。发布时应让浏览器能及时重新验证 `/sw.js` 和首页。
- Service Worker 不做运行时数据缓存，不接管 `/api/`、`/i/`、`/v/`、`/metrics`、S3 或 CDN 请求。所有 `/api/` 响应使用 `Cache-Control: private, no-store`。公开图片的 HTTP 缓存仍遵循下文的 UUID 和 immutable 规则，受保护图片仍为 `private, no-store`。离线壳不会提供历史图库或账户数据。
- 浏览器报告离线时，页面显示离线提示，可继续选图，上传和重试按钮暂停使用。恢复联网后自动请求账户、图库和整理数据，用户手动开始或重试上传。尚未提交的选图只在当前页面保留，刷新前请留意。失败队列沿用 IndexedDB，分片进度沿用 localStorage。

## 界面语言

右上角可切换中文和 English。第一次打开按浏览器语言列表选择首个支持的语言，均不支持时使用中文。手动选择保存在当前站点的 localStorage（`picplat-language`）。切换无需刷新，页面标题、表单、通知、无障碍标签、错误状态、日期和文件大小随之更新。文件名、相册名、标签等用户数据保持原样。

`web/src/i18n/` 下分语言维护词典，使用 i18next 和 react-i18next 处理复数、插值、语言回退和 React 更新。词典随应用壳打包，离线也能切换。TypeScript 校验翻译键和两份词典的结构。界面按请求状态与上下文选择本地化提示，失败队列保存错误类型。接口原有诊断字段仍供调用方使用。

## S3 配置步骤

1. 创建一个 S3 兼容存储桶。
2. 为运行服务的身份授予对象列表、读取、写入和删除权限。
3. 设置 `.env` 中的 `S3_BUCKET`、`S3_REGION`、`AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY`。
4. 使用 MinIO、R2 或其他兼容服务时设置 `S3_ENDPOINT`，并按需设置 `S3_PUBLIC_BASE_URL`。
5. 若希望稳定链接使用独立域名，设置 `PUBLIC_BASE_URL`。它会生成 `${PUBLIC_BASE_URL}/i/{key}`。
6. 按需设置 `MAX_UPLOAD_BYTES` 和 `THUMBNAIL_MAX_DIMENSION`。后者有效范围为 64 到 2048。
7. 设置 `ALLOW_NON_IMAGE`、`ALLOW_ANONYMOUS_UPLOAD`。关闭匿名上传后，通过 `X-Upload-Token` 请求头传入 `UPLOAD_TOKEN`。

### 账户、Token 与配额

账户功能默认关闭。保持 `AUTH_ENABLED=false` 或不设置它时，上传、图库和删除继续使用原有开放行为与可选的 `X-Upload-Token`。启用账户功能时，需要在首次启动前设置 `AUTH_ADMIN_USERNAME` 和 `AUTH_ADMIN_PASSWORD`，服务会创建第一个账户并把账户、会话、Token 和审计记录写入 `AUTH_DB_PATH` 指向的本地 SQLite 文件。Docker Compose 默认将该文件放在 `/data` 卷中，因此升级二进制时仍能保留账户状态。

选择本地 SQLite 是为了保持单二进制和零外部数据库依赖。连接使用 WAL、忙等待和进程内互斥，配额预留与释放在事务中完成，单进程并发请求具有一致结果。这个方案适合一个服务实例配一个持久卷，多实例共享同一文件和跨主机故障切换不在本轮范围内。需要多实例时应把账户存储替换为共享数据库，并保留同样的接口抽象。

密码使用 Argon2id 哈希，API Token 使用 SHA-256 哈希，明文 Token 只在创建响应和页面中显示一次。浏览器登录使用 `HttpOnly`、`SameSite=Lax` 会话 Cookie，写操作还需要 CSRF Cookie 和 `X-CSRF-Token`。脚本和移动端可使用 `Authorization: Bearer <token>`，Token 请求不需要浏览器 CSRF 头。登出、Token 创建和吊销、登录成功或失败、上传和删除都会写入审计表，日志中不会保存密码、会话值或 Token 明文。

`USER_QUOTA_BYTES` 和 `USER_QUOTA_FILES` 配置单个账户的容量与文件数上限，设为 `0` 表示不限制。配额计数在 SQLite 事务内预留，上传失败会回滚，删除会释放计数。启用账户后，上传对象使用 `users/<user-id>/` 前缀，图库和删除按账户隔离，`/i/` 原图直链与 `/v/` 变体默认仍公开，可独立启用下方的链接保护。启用账户时不会复用其他账户的 SHA-256 秒传索引，避免跨账户对象推断。

`RATE_LIMIT_LOGIN_PER_MINUTE`、`RATE_LIMIT_UPLOAD_PER_MINUTE` 和 `RATE_LIMIT_API_PER_MINUTE` 是每分钟的进程内滑动窗口限制。登录按来源地址限速，登录后的接口按账户限速。限制超出时返回 HTTP 429 和清晰错误消息。限速状态不写入磁盘，适合单进程单二进制部署，重启后会清空。

示例变量只在 `.env.example` 中提供变量名和空值，项目源码、测试、日志和文档不包含任何凭据。

### 图片访问与分享

下列四项均可独立启用。默认情况下，`/i/{key}` 与 `/v/{key}` 公开、不过期、不检查 Referer，继续用 HTTP 307 跳转到对象地址并缓存一年。不开启统计就不会创建统计文件，不设置刷新地址就不会发出 HTTP 钩子请求。

**启用签名或 Referer 白名单前**，请将桶设为私有，限制其他能直读 S3 的域名，并清理旧 CDN 缓存。受保护的请求先通过 Picplat 校验，再由后端流式返回对象，响应标记为 `Cache-Control: private, no-store`，应用会承担图片流量。已有浏览器缓存、下载副本及仍可公开读取的对象无法靠链接过期收回。反向代理或 CDN 必须保留原始路径、查询串、Host 和 Referer，遵守禁止缓存的响应头，并避免在访问日志中记录签名查询串。

#### 过期链接

通过环境变量 `LINK_SIGNING_KEY` 注入至少 32 字节的随机密钥。启用后，上传、秒传和图库列表自动签发 URL，`expires_at` 为 Unix 秒时间戳，详情预览显示当地到期时间。默认有效期和单次签发上限由 `LINK_TTL_SECONDS` 控制，默认 86400 秒。刷新图库可获取新的链接。

签名使用 HMAC-SHA256，覆盖应用内路径及完整查询串（含变体参数和 `exp`），最后附加 URL 安全的 `sig`。不要重排参数、追加参数或改写编码。缺少或无效签名返回 403，签名有效且当前时间达到到期秒数返回 410。更换密钥会使旧签名全部失效。开启后，既有未签名地址也会被拒绝。

同一张图可签发不同期限的链接，无需改写 S3 元数据或逐次查库。链接到期不会删除图片，也不支持逐条撤销。未开启账户时，公开图库仍能重新获取链接。若要限制谁能取得新链接，请启用账户并关闭桶的公开读取。

需要更短期限或自定义变体时，调用 `POST /api/images/sign`，请求体为 JSON。例如向 `/api/images/sign?w=800&f=webp` 提交以下内容。

```json
{"key":"2026/12/27/id-photo.png","ttl_seconds":600}
```

响应包含 `url` 和 `expires_at`。不传变体参数会签发原图，在请求体中设置 `"variant": true` 可签发默认 WebP。有效期可省略，指定时必须在 1 秒和配置上限之间。接口只签发指定的对象键，不检查对象是否存在。账户模式要求本人会话和 CSRF 头，或 Bearer API Token。未启用账户时，手动签发必须配置 `UPLOAD_TOKEN` 并传入 `X-Upload-Token`，即使允许匿名上传也一样。未启用签名时此接口返回 501。

#### 防盗链

`REFERER_ALLOWLIST` 为逗号分隔的主机名，例如 `example.org,*.example.org`。留空关闭检查。通配符仅匹配一级或多级子域，根域要单列。规则忽略大小写和端口，不填写协议、路径或端口。只接受 HTTP(S) 来源，来源不匹配或格式错误返回 403。默认 `REFERER_ALLOW_EMPTY=true` 允许直接打开链接或不发送 Referer 的客户端，设为 `false` 则拒绝缺失或空值。

仅 `/i/` 和 `/v/` 应用这些检查。请求自身的主机与端口、`PUBLIC_BASE_URL` 的主机自动放行。图库使用同源缩略图和 `preview_url` 预览，复制时仍使用分享地址。启用签名后，预览和分享都必须有有效签名。若浏览器完全禁发 Referer，严格的空值策略也会阻止其预览。Referer 可以伪造，适合减少盗链，敏感分享应同时启用签名。

#### 访问统计

设置 `ACCESS_STATS_ENABLED=true`。访问 `GET /api/stats` 查看总量，或 `GET /api/stats?key=2026%2F12%2F27%2Fid-photo.png` 查看单图。返回 `key`（总量时为 `null`）、`direct`、`variant` 和 `total`。未启用返回 501。账户模式只允许本人查询自己的汇总和单图，沿用 API 限速。开放模式默认公开统计，关闭匿名上传后需提供 `X-Upload-Token`。

- 只计到达 Picplat 并开始返回图片或 307 的 GET。原图详情预览计入直链，`/v/` 与带变体参数的 `/i/` 按原图键合计为变体。HEAD、受保护的缩略图请求和错误响应不计。浏览器或 CDN 直接命中不会到达服务，307 也无法确认下游下载是否成功。删除图片后保留历史计数。
- 只保存对象键和累计值。独立 SQLite 文件 `ACCESS_STATS_DB_PATH` 默认位于 `./data/picplat-stats.sqlite`，Compose 使用 `/data` 卷。它与账户库分开，采用 WAL，无账户或无 S3 时也可查询。每实例单独累计。
- 图片处理仅尝试写入有界内存队列，后台每秒或每 512 次访问聚合后事务写入，查询会先提交队列中先到达的计数。队列满、写入失败或进程异常退出可能丢失部分计数，适合流量观察。统计不向 S3 写入任何数据。

#### CDN 刷新

配置 `CDN_PURGE_URL` 后，每次成功写入或删除原图向该固定地址异步发送一次 JSON 请求。`CDN_PURGE_METHOD` 支持 `POST`（默认）、`PURGE` 和 `DELETE`。可通过 `CDN_PURGE_TOKEN` 注入 Bearer 凭据，生产环境使用 HTTPS。当前上传使用新 UUID，对象写入事件为 `upsert`，删除事件为 `delete`。秒传命中、生成变体和失败的上传不触发刷新。

请求包含以下字段，接收方可按所用 CDN 的规则转换或合并请求。

| 字段 | 内容 |
| --- | --- |
| `event`、`key` | 事件名和原图对象键 |
| `urls` | 无签名的直链、变体入口、缩略图入口，以及原图和缩略图的对象 URL |
| `prefixes` | 上述三个入口附带 `?` 的前缀，覆盖不同参数、签名和受保护缩略图，以及 S3 变体缓存目录的 URL 前缀 |

未配置 `PUBLIC_BASE_URL` 时，应用入口使用相对路径。接收方须处理前缀才能清除所有变体。钩子超时为 5 秒，不跟随重定向。队列满、超时或非 2xx 会记录警告，不会回滚图片操作。队列不持久化，不自动重试。

## Docker

```bash
docker compose up --build
```

`docker-compose.yml` 默认只暴露应用端口，S3 变量仍从宿主机环境或 compose 的 `environment` 注入。不要把密钥写进镜像、仓库或 compose 文件。

## 功能

拖拽、点击选择、剪贴板粘贴、多文件队列上传，最多同时上传 3 个任务，支持进度、取消、失败重试和失败队列持久化。失败项与文件内容保存在浏览器 IndexedDB，刷新页面后仍可重试。图片类型校验和大小限制仍由前后端共同执行。图库支持按文件名、标签、相册搜索，按相册、标签、文件夹筛选，排序、游标分页、相册和标签管理、批量打标签/移动、详情预览、删除和批量删除。图库使用 `@tanstack/react-virtual` 行虚拟化，加载更多与虚拟滚动窗口联动。删除相册或标签只解除归属，不删除图片本体。详情页支持直链、WebP 变体、Markdown、HTML `img`、BBCode 复制，并提供深色/浅色模式、响应式布局、键盘可达按钮和 toast 反馈。

## 验证

```bash
bun install
bun run build
bunx tsc --noEmit
cargo fmt --check
cargo check
cargo test
```

健康检查会返回版本、存储模式、上传大小限制和缩略图配置。服务统一附加内容类型嗅探保护、CSP、Referrer-Policy 和 Permissions-Policy 响应头。

### Playwright 端到端验证与 CI

首次在本机安装 Chromium 后，日常运行只需 `bun run e2e`。该命令自动构建前端和 Rust 调试二进制，然后运行全部用例。

```bash
bun install --frozen-lockfile
bunx playwright install chromium --only-shell
bun run e2e
```

Linux CI 可在准备好 Node.js 24、Bun、Rust 稳定版和项目编译依赖后，依次执行下面的命令。安装浏览器系统依赖需要相应权限。若已有兼容的本地 Chromium，可省略浏览器安装并设置 `PLAYWRIGHT_CHROMIUM_EXECUTABLE_PATH` 指向可执行文件。

```bash
bun install --frozen-lockfile
bunx playwright install --with-deps chromium --only-shell
bunx tsc --noEmit
cargo fmt --check
cargo check --locked
cargo test --locked
bun run e2e
```

每个用例在独立临时目录启动真实的 Axum 服务，使用随机回环端口、独立 SQLite 数据和生产构建的页面。存储用例使用 `s3-test-server` 模拟 S3，Rust 通过 AWS SDK 读写对象。测试按需生成临时凭据，无需 Docker、云端账户或工作区 `.env`。如已完成构建，可用 `bunx playwright test e2e/shell.spec.ts` 单独运行应用壳测试。

| 测试文件 | 覆盖范围 |
| --- | --- |
| `shell.spec.ts` | 无 S3 健康检查与 503 降级、移动端、双语切换与持久化、安装资源、断网刷新与恢复、缓存和导航边界 |
| `queue.spec.ts` | 混合成功与失败、剪贴板粘贴、取消、重试、重复上传、分片中断并刷新后续传 |
| `delivery.spec.ts` | 上传、图库、预览、复制五种格式、原图字节、变体格式与尺寸、签名链接和删除 |
| `library.spec.ts` | 相册、标签、文件夹、批量整理、搜索、筛选、虚拟列表和游标翻页 |
| `auth.spec.ts` | 登录失败与成功、会话持久化、CSRF 校验、账户上传、API Token 创建与吊销、退出 |

当前取舍是保留 S3 作为图片本体和直链 key 的事实源，使用同一持久卷上的独立 SQLite catalog 保存可变元数据和 FTS5 搜索索引。列表请求先按账户 scope 对 S3 对象做 reconcile，再从 catalog 过滤和分页。这样能兼容此前没有整理元数据的对象，也能在对象被外部删除时清掉脏索引。单进程 SQLite 适合现有单二进制部署，多实例共享 catalog 不在本轮范围内。排序分页仍会扫描当前 scope 的 catalog 记录并使用稳定不透明游标，大规模对象桶后续可接入专用索引服务。更完整的产品演进记录在 `ROADMAP.md`。
