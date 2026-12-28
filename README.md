# Picplat

Picplat 是一个无需注册的公共图床，也支持上传音频和视频。Rust / Axum 提供 API 和媒体交付，SQLite 保存目录，私有 S3 兼容桶保存媒体文件和恢复清单。React 页面支持拖放、粘贴、多文件排队、断点续传、中英切换和离线应用壳。

**默认上传为 `unlisted`。** 持有链接或 media ID 的人可以查看原图、变体和元数据。选择 `public` 后，审核通过的图片才会进入公共图库、文件名搜索和标签搜索。改回 `unlisted` 不会撤回已分享的链接。请勿上传敏感内容。

每次上传只返回一次管理令牌。浏览器默认将上传回执保存在同源 IndexedDB 的 `receipts` 对象存储中，包含图片信息、链接和管理令牌。请在清理站点数据或更换设备前导出重要回执，之后可导入备份恢复管理权限。上传者可以改名、改标签、切换公开状态，也可以凭管理令牌永久删除自己上传的图片。

集合也有独立回执。浏览器在同一 IndexedDB 的 `collections` 中保存 ID、标题和集合管理令牌。“我的上传”可统一导出、导入两类回执。备份仍为版本 1，新增可选 `collections` 数组，旧备份可直接导入。导入只接受同源数据并跳过本机已有记录。备份含明文令牌，请妥善保管。访客令牌和评论删除令牌只留在当前浏览器。

## 启动

需要稳定版 Rust、Bun 和可写的数据目录。Playwright 测试还使用 Node.js 24 的 `node:sqlite`。

```sh
cp .env.example .env
bun install --frozen-lockfile
bun run build
cargo run --locked
```

默认打开 http://localhost:3000 。开发时也可运行 `bun run dev`，Vite 将 `/api/`、`/i/`、`/v/` 转发给本地 3000 端口。无 `S3_BUCKET` 时页面和健康检查仍可用，图库和上传返回 503。

生产部署可运行 `cargo build --release --locked`，从包含 `web/dist` 的工作目录启动 `target/release/picplat`。也可运行 `docker compose up --build -d`，Compose 将数据库放在持久卷 `/data`，默认映射 3000 端口。公网部署请启用 HTTPS，反向代理的请求体限制需容纳文件及表单开销。

1. 准备**专用私有桶**。禁止匿名读取、列举及写入，尤其是 `_media/` 和 `_staging/`。升级旧服务时先关闭桶和历史 CDN 源站的公开权限。公开图片统一由应用交付。
2. 设置 `S3_BUCKET`、`S3_REGION`。兼容存储填写 `S3_ENDPOINT`，会启用路径式访问。凭据使用 AWS SDK 默认凭据链或 `AWS_ACCESS_KEY_ID`、`AWS_SECRET_ACCESS_KEY`、可选 `AWS_SESSION_TOKEN`。需要桶列表、对象读写删除、分片列举和中止权限。
3. 为 `_staging/` 设置过期和中止未完成分片的生命周期规则。桶开启版本控制时，非当前版本依照桶策略回收。
4. 使用单个 Picplat 进程管理一套数据库和一个桶。备份 `CATALOG_DB_PATH` 及相应的 S3 对象，SQLite 运行中用在线备份工具。旧版升级请先阅读下文的迁移说明。

### 浏览器直传 S3

默认 `S3_DIRECT_UPLOAD=true`。浏览器必须能访问签名所用的桶地址。HTTPS 站点使用 HTTPS 桶端点，反向代理需保留原始 Host、查询串和签名头。服务端只在站点 CSP 的 `connect-src` 放行该存储源。桶保持私有，AWS S3 控制台的 CORS 配置示例如下。把域名换成实际的网页源，开发环境可另加 `http://localhost:5173`。

```json
[
  {
    "AllowedOrigins": ["https://pics.example.com"],
    "AllowedMethods": ["PUT"],
    "AllowedHeaders": ["content-type", "if-none-match", "x-amz-checksum-sha256"],
    "ExposeHeaders": ["ETag"],
    "MaxAgeSeconds": 300
  }
]
```

兼容服务需支持 SigV4、条件写入、SHA-256 校验和、带 `ChecksumMode=ENABLED` 的 HEAD、Range、分片 SHA-256 以及浏览器 CORS。若缺少这些能力，或桶只在内网可达，设 **`S3_DIRECT_UPLOAD=false`** 并重启服务、刷新页面。网页会使用原表单及后端分片接口，直传接口关闭。两种模式都保留旧 API。直传失败时不会自动把同一文件再发给后端。SSE-KMS 桶需为上传与校验授予对应 KMS 权限。

1. 网页读取 `GET /api/health` 的 `direct_upload`、大小限制及分片参数。按文件头识别类型，以 Blob 切片移除 JPEG APP1 Exif、PNG eXIf、WebP EXIF，保留编码数据及动画。每次按至多 1 MiB 更新 SHA-256。浏览器从图片、视频首帧或音频内嵌封面生成独立 WebP，长边不超过 `THUMBNAIL_MAX_DIMENSION`，上限 2 MiB。无法解码预览时仍可上传可识别的原件。
2. `POST /api/upload/prepare` 发送 JSON，包含 `display_name`、可选的 `visibility` 和 `tags`、清理后的 `size`、`content_type` 和 64 位小写十六进制 `sha256`。可附 `preview: {sha256, size}`、时长、视频尺寸及续传用的 `upload_id`。命中已审核通过的内容时，直接返回 `{receipt}`，无需再 PUT 或 finalize。每次复用照常审核并签发独立的管理令牌，无法管理之前的记录。**持有摘要、大小和类型即可尝试复用，包括未列出的内容**。不要公开私有文件摘要。只允许凭已有回执秒传的部署应关闭直传。
3. 未命中时，服务器先按来源 IP 限速并在 catalog 预留原件和预览图的字节数。`DIRECT_UPLOAD_QUOTA_BYTES` 默认全站 2 GiB，最多同时预留 1024 个会话，超限返回 429。返回 `{upload_id, chunk_size, puts, preview}`。每项包含 `url` 和 `headers`，15 分钟内用原样请求头 PUT 对应 Blob。签名绑定长度、类型和 `x-amz-checksum-sha256`，浏览器自动生成 Content-Length。条件写入保护已存在的对象。会话 ID 和签名 URL 均为临时凭据，不应写入日志。
4. 文件达到 `MULTIPART_THRESHOLD_BYTES` 且超过一个块时，额外发送按 `MULTIPART_CHUNK_BYTES` 分块的十六进制摘要数组 `parts`。按顺序上传 `puts` 的各片，重试时带上会话 ID，服务端从 S3 列出已完成片并在对应位置返回 `null`。单 PUT 使用整文件 SHA-256。S3 分片的 SHA-256 只有 COMPOSITE 模式，因此分片地址使用 **各片二进制 SHA-256 串联再算 SHA-256**，HEAD 核对其 Base64 加 `-片数`。客户端报告的整文件摘要只用于查找已验证的单 PUT 对象。更改分片大小或切换传输模式可能产生不同地址。
5. `POST /api/upload/finalize` 发送 `{"upload_id":"…"}`。分片在最终键 `blobs/{hash}` 合并。后端对原件和附图分别 HEAD 核对大小、SHA-256、类型，随后 Range GET 嗅探头部与解析图片尺寸。PNG、GIF、BMP 和 WebP 仅读 32 字节，其余最多 64 KiB，小文件可能落在此范围内。过大的元数据头或超出窗口的 SVG 文档可能无法通过验证。视频尺寸和音视频时长是客户端提供的显示信息。若启用变体水印，直传图片的浏览器预览在交付时加水印。校验通过才写恢复清单、登记目录并返回普通上传回执。此流程没有临时对象、CopyObject、完整原件 GET 或后台缩略图任务。头部校验不能证明每帧可解码、EXIF 已被第三方客户端删除或预览与原件一致。

校验失败时尝试立即清理无引用对象。过期或中断的直传由启动及每小时清扫处理，按内容加锁、核对有效会话及目录引用，删除孤儿原件和预览图，并中止未完成分片。失败时保留会话重试。已结束会话保留到签名过期，以便清理迟到的 PUT。为 `blobs/` 设置中止未完成分片的生命周期规则，**不要给此目录设置统一的对象过期时间**。未完成的会话仅在 catalog 内，丢失数据库后无法通过清单找回这些会话。


## 数据和链接

| 对象 | 用途 |
| --- | --- |
| `blobs` | 按内容摘要去重。直传使用 `blobs/<hash>`，随附图使用 `_thumbs/blobs/<hash>/<preview_hash>.webp`。记录不透明对象键、字节数、实际 MIME、媒体类型、时长和尺寸。`_blobs/<sha256>.<ext>` 的后缀由内容决定。 |
| `media` | 每次上传独立生成 UUID，通过 `blob_id` 引用 `blobs.seq`。保存显示名、可见性、管理令牌哈希、创建时间、审核状态和可选旧链接映射。 |
| `tags`、`media_tags` | 标签字典及按媒体和位置排列的关联表。`media_tags.media_id` 引用 `media.seq`，`reports.media_id` 仍使用对外 UUID。 |
| `_media/<id>.json` | 每条 media 一份私有恢复清单，包含 blob 描述、用户元数据和令牌哈希。`x-amz-meta-display-name` 使用 UTF-8 的 Base64URL 无填充编码，改名时同步更新。 |
| `_thumbs/`、`_variants/` | 按 blob 生成并共享的 WebP 缩略图和参数化变体。转码任务也使用 blob 的存储键。 |
| `collections`、`collection_items` | 集合元数据及有序收录关系。只保存资源引用。 |
| `likes`、`comments` | 每行归属一个资源或集合。唯一索引和触发器在同一事务更新榜单计数。 |
| `reports`、`multipart_sessions`、`direct_uploads` | SQLite 中的举报记录、分片和直传会话。不会随 S3 清单恢复。 |

后端兼容上传先校验单文件上限，按实际内容识别 JPEG、PNG、WebP 和 GIF。使用 `img-parts` 在容器层剥离 JPEG、PNG、WebP 的 EXIF，再解码验证、计算摘要和大小。GIF 保留动画。EXIF 清理不覆盖所有自定义元数据，也不保证自动纠正拍摄方向。单边解码上限为 16384，解码器内存预算为 128 MiB。

同一内容的并发上传按 blob 串行写入，不同内容独立处理。相同字节只写一份 blob，每次都生成独立 media、链接和令牌。每次发布都执行配置的审核流程。删除或下架在 SQLite 事务中检查对该 blob 的剩余引用，最后一个引用消失时回收原图、缩略图和所有变体。S3 清理失败时保留零引用行，重启后重试。

### 音频内嵌封面

关闭直传时，普通上传和分片上传完成后，服务端优先选取标为正面的内嵌图片，未标明正面时尝试第一张图片。支持的来源如下。

| 音频格式 | 封面来源 |
| --- | --- |
| MP3 | ID3v2 的 `APIC` |
| FLAC | `PICTURE` 元数据块 |
| M4A、纯音频 MP4 | iTunes `covr` |
| Ogg Vorbis、Opus | `METADATA_BLOCK_PICTURE` |
| WAV、AIFF | 文件内 ID3v2 的 `APIC` |
| WMA | FFmpeg 能识别为附图的 `WM/Picture` |

除 WMA 外，上述标签由 Lofty 读取。Docker 镜像已包含 FFmpeg 和 ffprobe。自行部署时缺少 FFmpeg 会跳过 WMA 封面，缺少 ffprobe 会省略时长徽标。

封面只接受实际可解码的 JPEG、PNG 和 WebP，最大 8 MiB，每边最多 4096 像素，服务端解码内存预算为 64 MiB。SVG 和外链图片不会展示。原音频保持不变，内嵌标签仍随原文件下载。封面按 `THUMBNAIL_MAX_DIMENSION` 生成 WebP，与视频共用 `_thumbs/`。上传回执、列表和详情通过 `thumbnail_url` 提供 `/i/{id}?thumbnail=1`，相同内容的秒传复用已生成的缩略图。

没有可用封面或处理失败时，音频照常上传，API 省略 `thumbnail_url`。图库、“我的上传”和播放器显示音乐图标。上传队列在浏览器本地尝试预览，不影响上传。升级后不会批量扫描旧文件，重新上传同一音频可补生成封面，旧回执可在“我的上传”中刷新。

### 服务端懒生成与 FFmpeg 取舍

直传的浏览器预览是快路径。原件没有预览时，首次查看资源或请求缩略图会在目录库把 `preview_state` 从 `missing` 原子切到 `pending`，复用现有转码队列生成。成功后生成的 WebP 以内容摘要写入 `_thumbs/` 并更新 `preview_hash`，图库下一次读取即可看到。失败会写入 `failed`，同一内容不重复尝试。状态只保存在 catalog，队列库只负责调度，原件直链和交付不受影响。视频使用 presigned GET URL 交给 FFmpeg，音频只读取受限 Range 的标签，图片只做一次完整 GET。旧数据也按同一状态机在首次访问时补齐。

视频解码器的轻量 Rust 方案无法覆盖项目允许的 MP4、WebM、Matroska、HEVC 等容器与编码组合。`openh264` 仅覆盖 H.264，`rav1d` 仅覆盖 AV1，二者仍需要额外解复用器。`ffmpeg-next` 和 GStreamer 也只是系统 FFmpeg/GStreamer 的绑定，因此本项目不引入新的 Rust 解码子系统。服务端视频预览默认留空，浏览器预览失败时回退为图标。部署环境若已有 FFmpeg，队列会用固定参数和受限协议白名单尝试抽帧，缺少命令时优雅地把任务标记为 `failed`。

默认 `Dockerfile` 构建的是 slim 镜像，不安装 FFmpeg。需要视频服务端兜底时显式构建 full 变体即可：

```sh
docker build --build-arg INSTALL_FFMPEG=true -t picplat:full .
```

两种镜像共用同一应用和配置，不需要运行时插件或额外服务。slim 变体减少 FFmpeg 及其编解码器依赖，full 变体以镜像体积换取可选的视频抽帧能力。

## API

以下路径相对于应用根地址。JSON 请求发送 `Content-Type: application/json`。`/api/` 下的响应禁止缓存，管理令牌只经请求头传递。

### 上传和管理

```sh
base=http://localhost:3000
curl -sS "$base/api/upload" \
  -F 'file=@photo.jpg' \
  -F 'visibility=unlisted' \
  -F 'tags=["旅行","海边"]'
```

表单接受一个 `file`，可用 `display_name` 显式传入原文件名。保留 Unicode、空格和标点，只清除控制字符及两种路径分隔符。清理后要求 1 到 1024 个 UTF-8 字节，超限直接拒绝。`tags` 可用 JSON 数组、逗号分隔文本或重复字段，最多 32 项，每项 1 到 80 个字符。JSON API 使用字符串数组。可见性为 `public` 或 `unlisted`，省略时一律为 `unlisted`。

普通上传、分片完成和秒传返回相同结构。以下示例省略了部分图片属性。

```json
{
  "media": {
    "id": "6cf105c8-0821-47dc-998b-ed39df933766",
    "display_name": "photo.jpg",
    "visibility": "unlisted",
    "tags": ["旅行", "海边"],
    "url": "/i/6cf105c8-0821-47dc-998b-ed39df933766",
    "moderation_status": "approved"
  },
  "management_token": "<仅本次返回>"
}
```

将回执的 ID 和令牌分别放入 `id` 和 `token`。服务端仅保存随机 32 字节令牌的 SHA-256，普通查询不会返回令牌或哈希。

```sh
curl -sS -X PATCH "$base/api/media/$id" \
  -H "X-Management-Token: $token" -H 'Content-Type: application/json' \
  -d '{"visibility":"public","display_name":"日落 🌅.jpg","tags":["海边"]}'
curl -sS -G "$base/api/media" --data-urlencode 'tag=海边' -d 'limit=20'
```

| 请求 | 行为 |
| --- | --- |
| `GET /api/media` | 只列出公开且审核通过的图片。`q` 匹配名称或标签子串，`tag` 精确筛选。`sort` 可为 `newest`、`oldest`、`largest`、`likes`、`comments`。`limit` 默认 40，范围 1–100。返回 `items`、`next_cursor`、`has_more`，下一页沿用筛选和排序并传 `cursor`。 |
| `GET /api/media/{id}` | 按 ID 获取已通过审核的单图元数据，包含 `unlisted`。返回网址、尺寸、大小、内容类型、创建时间及可用的转码状态。待审或拒绝的记录只能用该 media 的 `X-Management-Token` 刷新状态，响应不包含任何交付链接。 |
| `PATCH /api/media/{id}` | 传 `X-Management-Token`，可分别修改 `display_name`、`visibility`、`tags`。空数组清空标签。令牌缺失或错误返回 403。 |
| `DELETE /api/media/{id}` | 传该 media 的 `X-Management-Token`，永久删除自己的 media。令牌缺失或错误返回 403。删除会使直链和变体返回 404，并在 blob 没有其他引用时回收原图、缩略图和变体。 |
| `POST /api/upload/instant` | 凭原图 `X-Management-Token`，传 `{"source_id":"…","display_name":"副本.jpg"}` 及可选可见性、标签。复用原图字节，签发独立回执。本接口要求原回执。开启直传后，prepare 另支持按内容复用。 |
| `POST /api/media/{id}/report` | 传 `{"reason":"举报理由"}`，长度 1–1000 字符。返回 201，仅记录，图片状态不变。 |
| `DELETE /api/admin/media/{id}` | 仅站长可下架。成功返回 204，源站链接已失效但对象回收待重试时返回 202。 |

站长令牌还可以使用以下审核闭环接口。`GET /api/admin/media` 默认返回 `pending`，通过 `?status=rejected` 或 `?status=approved` 查看其他状态，`limit` 范围为 1–100。`PATCH /api/admin/media/{id}` 传 `{"moderation_status":"approved"}` 或 `{"moderation_status":"rejected"}` 做人工裁决。`GET /api/admin/reports` 返回最新举报的媒体或评论 ID、理由和时间，评论举报也含被举报的正文。审核接口返回的 pending/rejected 记录只含元数据，避免把不可用的分享操作展示给管理端。迟到的审核 webhook 不会覆盖已经完成的人工裁决。
队列条目还提供 `admin_content_url`。请求该地址时带 `X-Admin-Token` 可读取待审或拒绝媒体的原件，响应 `private, no-store`，普通 `/i/` 和 `/v/` 交付仍拒绝未审核媒体。

### 集合与策展

打开“集合”新建集合，或在资源预览中选择已有集合。集合页 `/c/{id}` 支持粘贴资源直链、选择本机上传、上下移动条目及复制每项的独立直链。部署在反向代理后时，将 `/c/` 转发到 Picplat 或让该路径返回应用的 `index.html`。文件直链 `/i/{id}` 仍交付原文件。分享讨论时请复制预览中的 `/#media/{id}` 链接。

| 接口 | 行为 |
| --- | --- |
| `POST /api/collections` | JSON 传 `title`（1–120 字）、可选 `description`（最多 2000 字）、`tags`（同资源）、`visibility`（默认 `unlisted`）和 `items`（默认空）。201 返回 `{collection, management_token}`。 |
| `GET /api/collections` | 只列出公开集合，含简介、标签、`item_count` 和互动计数。`q` 搜索标题、简介或标签子串，`tag` 精确筛选。分页与图库相同，排序支持 `newest`、`likes`、`comments` 和 `oldest`。 |
| `GET /api/collections/{id}` | 包含未列出集合。返回集合（含相对链接 `url`）及按顺序排列的 `items`，每项都是与资源详情相同的视图，沿用签名、缩略图和下载链接策略。 |
| `PATCH /api/collections/{id}` | 用集合的 `X-Management-Token`，只传需要修改的字段。传 `items` 时按数组完整替换顺序，空数组清空。返回更新后的详情。 |
| `DELETE /api/collections/{id}` | 用集合的 `X-Management-Token` 删除集合、收录关系及其互动。资源本身、资源上的互动和直链保留。 |

例如，以下请求创建一个未列出集合，依次收录他人的公开资源和自己的未列出资源。
```json
{
  "title": "沿海日记",
  "description": "清晨的海与山",
  "tags": ["旅行"],
  "items": [
    {"media_id": "公开资源 ID"},
    {"media_id": "我的未列出资源 ID", "management_token": "该资源的上传令牌"}
  ]
}
```

每个集合可收录 0–100 个不同的已审核通过资源。首次收录未列出资源需验证它的上传令牌。**加入公开集合会公开该资源的存在和直链**，但资源仍不进入公共图库。新收录此类资源到公开集合，或把含此类资源的集合改为公开，需明确传 `confirm_unlisted: true`，否则返回 409。已收录项调整顺序无需重传令牌。资源被删除、撤回公开或审核下架时，同一事务解除相应收录关系，重新公开也不会自动恢复。

### 匿名点赞和评论

下表的 `{target}` 可替换为 `media/{id}` 或 `collections/{id}`。未列出内容可经链接互动，始终不参与公开列表排序。API 的资源和集合均含 `like_count`、`comment_count`，后者包含回复。两个公开列表都采用游标分页，热度相同时按创建时间和 ID 降序。游标绑定列表、排序、搜索词、标签和页大小。计数是实时的，翻页期间热度变动的条目可能跨越游标，刷新可获得最新排名。

| 接口 | 行为 |
| --- | --- |
| `PUT` / `DELETE /api/{target}/like` | 传随机 `X-Visitor-Token`（16–128 字节）点赞或取消。重复请求幂等，返回 `liked` 和两项计数。 |
| `GET /api/{target}/comments` | `sort=newest\|oldest`，`limit` 默认 30，范围 1–100，继续加载传 `cursor=上一页的 next_cursor`。返回 `items`、`next_cursor`、两项计数及当前访客的 `liked`（无访客令牌时为 false）。 |
| `POST /api/{target}/comments` | JSON 传 `body`（去首尾空白后 1–1000 字，最多两个链接），可选 `nickname`（最多 32 字，不含链接）及 `parent_id`（同一对象的顶层评论）。201 返回 `{id, management_token}`。 |
| `DELETE /api/comments/{id}` | 传该评论的 `X-Management-Token`。删除后其回复保留为顶层评论，原文和引用消失。 |
| `POST /api/comments/{id}/report` | 传 `{"reason":"…"}`，沿用资源举报限制。站长经 `GET /api/admin/reports` 查看 `comment_id`、`comment_body` 和理由，用 `DELETE /api/admin/comments/{id}` 下架。两者均需 `X-Admin-Token`。 |

浏览器在本地保存访客令牌和本人评论的删除令牌。服务端只存令牌的 SHA-256 哈希，按目标和访客哈希去重。更换浏览器或清除数据会更换访客身份。除普通 API 限速外，点赞与取消合计每 IP 每分钟 60 次，发评论与回复合计每 IP 每分钟 12 次，资源和集合共用相应额度。

### 后端兼容路径的分片续传

1. `POST /api/upload/multipart` 发送 `{"filename":"大图.png","size":9000000,"visibility":"public","tags":["旅行"]}`。也接受 `display_name`。可选 `sha256` 只校验原始传输完整性。响应包含随机 `upload_id` 和 `chunk_size`。
2. `POST /api/upload/multipart/{upload_id}/parts/{n}` 发送二进制分片，从 1 开始，末片按剩余长度。保存返回的 `part_number` 和 `etag`。`GET /api/upload/multipart/{upload_id}` 返回已上传分片，重试只补传缺失部分。
3. `POST /api/upload/multipart/{upload_id}/complete` 传 `{"parts":[{"part_number":1,"etag":"…"}]}` 或 `{}` 使用服务端完整列表。S3 在私有临时键合并，校验后进入统一上传流程，客户端摘要不会用作 blob ID。
4. `DELETE /api/upload/multipart/{upload_id}` 仅中止尚未完成的会话。请像保护临时凭据一样保护会话 ID。

### 媒体交付与 CDN 缓存

- `/i/{id}` 和 `/i/{id}.jpg` 直接返回媒体内容，`?download=1` 触发下载，`Content-Disposition` 使用当前显示名和 RFC 5987 UTF-8 编码。`?thumbnail=1` 获取缩略图。`/v/{id}?w=1200&h=900&q=82&f=webp` 按比例缩小，支持 WebP、JPEG、PNG，宽高参数各为 1–4096，质量为 1–100。直链也接受变体参数。
- 默认链接长期有效。可选 `LINK_SIGNING_KEY` 至少 32 字节，应用自动签发精确匹配路径和查询串的限时链接。过期后凭 ID 重新取元数据，签名仅用于控制链接寿命。防盗链白名单 `REFERER_ALLOWLIST` 支持 `example.org,*.example.org`。
- **私有 S3 桶不影响 CDN 缓存。** 将 `PUBLIC_BASE_URL` 设为 CDN 域名（含协议），让 CDN 回源到 Picplat，保留路径和查询串，并遵循应用的 `Cache-Control`。缓存未命中时，Picplat 用服务端凭据读取私有桶，桶无需开放匿名访问。
- `/i/` 和 `/v/` 的成功响应（含缩略图和下载）默认返回 `Cache-Control: public, max-age=31536000, immutable`，浏览器和 CDN 可缓存一年。仅当启用签名链接或 Referer 白名单时，统一返回 `Cache-Control: private, no-store`。
- **要在删除或下架后及时清除 CDN 副本，请配置 purge 钩子 `CDN_PURGE_URL`。** 未配置或清除失败时，CDN 可能继续提供图片直到缓存过期。启用签名或防盗链时，也应清除 CDN 中已有的公开副本。
- 清除 CDN 缓存无法撤回浏览器已缓存的副本。图片改名后，浏览器仍可能从缓存的 `Content-Disposition` 中读到旧的下载文件名。
- `CDN_PURGE_URL` 在发布、编辑、审核结果变更、站长下架和上传者删除后接收异步 `upsert` / `delete` 事件，含 `key`（media ID 或旧链接别名）、`urls` 和 `prefixes`。适配器应一并清理扩展名和查询串版本。可选 Bearer 凭据及请求方法见 `.env.example`。刷新失败记录警告。

### 审核和运维

- 图片上限 `MAX_UPLOAD_BYTES` 默认 10 MiB，音频上限 `MAX_AUDIO_UPLOAD_BYTES` 默认 64 MiB，视频上限 `MAX_VIDEO_UPLOAD_BYTES` 默认 256 MiB，分片阈值和块大小默认 8 MiB。网页从 `GET /api/health` 读取这些限制后预检文件并选择上传接口。`RATE_LIMIT_UPLOAD_PER_MINUTE` 和 `RATE_LIMIT_API_PER_MINUTE` 对连接来源 IP 分别限速，默认每分钟 30 次初始化、普通上传和完成请求，以及 120 次分片请求。设 0 可关闭对应限制。超限返回 429 和 `Retry-After: 60`。服务不信任任意转发头，代理后所有连接可能共享代理 IP，请在可信入口同步限制真实客户端及变体流量。
- `MODERATION_WEBHOOK_URL` 接收 `event=upload`、5 分钟有效的私有对象读取链接 `get_url`、blob 存储键 `key`、`sha256`、`size`、`content_type`、`width`、`height`。返回 JSON `status` 为 `approved`、`pending` 或 `rejected`。异步默认待审，失败保持待审。同步模式 `MODERATION_SYNC=true` 拒绝返回 422，钩子异常返回 502。未通过审核的图片不能进入图库或经直链读取。
- 设置随机 `ADMIN_TOKEN` 才会注册站长接口，请求头为 `X-Admin-Token`。可在 catalog 执行 `SELECT media_id,comment_id,reason,created_at FROM reports ORDER BY id DESC;` 查看举报。启用 `ACCESS_STATS_ENABLED` 后，站长可用 `GET /api/admin/stats` 或 `?id=…` 查看成功的原图和变体 GET 次数。缩略图和 HEAD 不计入。
- `THUMBNAIL_MAX_DIMENSION` 控制缩略图长边，默认 640。`WATERMARK_SCOPE` 可设为 `off`、`direct`、`variants` 或 `both`，文字水印需提供可读字体文件。变更水印后清理相关衍生缓存。
- `GET /api/health` 提供 S3 就绪状态、上传限制和处理配置。`/metrics` 暴露 Prometheus 请求量和延迟，按路由模板聚合。生产环境建议仅向监控系统开放。响应有 `X-Request-ID`，日志为 JSON。

## 从旧版升级及恢复

### 已经有 `blobs` 和 `media` 表的站点

**目录 v6 是单向升级。** 启动时在一个事务中自动迁移。v6 新增 `blobs.preview_state`，取值为 `missing`、`pending`、`ready` 或 `failed`，并把已有 `preview_hash` 标为 `ready`。旧对象无需改名、重传或批量扫描，首次查看时按状态机懒生成。v5 升级新增 `direct_uploads` 会话表、过期与内容索引，以及 `blobs.preview_hash` 和相应视图字段。旧清单仍可恢复。v3 先增加集合、条目、点赞、评论、计数及排序索引，并保留原举报 ID 和内容，扩展举报表以支持评论。旧资源计数从零开始。媒体 ID、管理令牌和 S3 清单格式保持不变。集合、互动、举报和预览状态只存在目录库，必须备份该库才能恢复。

v3 之前的数据库会先执行原有升级。旧程序和直接查询 `media.tags`、用十六进制文本关联 `media.blob_id` 的脚本不兼容。v3 用整数关联表，按上传顺序保存标签，两种哈希在库内各占 32 字节。只读查询可以使用 `media_details` 视图，避免导出其中的管理令牌哈希。

1. 停止所有 Picplat 进程和写入，备份同一时间点的专用桶、目录库、转码队列和已启用的统计库。下面以默认目录和 SQLite 命令行为例。按实际配置修改路径，保管好备份。不要单独复制带有未合并 WAL 的主文件。
2. 保留原来的 `CATALOG_DB_PATH` 和 S3 配置，启动**一个**新版进程。表、有效举报、标签和搜索索引在一个事务中迁移。未启用自动回收的旧库还要执行一次 `VACUUM`，需要为新旧表、WAL 和临时副本预留磁盘空间。首次启动会比日常启动慢。表迁移失败会回滚，若后续空间整理中断，处理磁盘问题后重启会重试。
3. 对照备份检查媒体数、几个旧链接和回执，确认能编辑、搜索和继续分片上传。版本应为 `6`，`auto_vacuum` 为 `2`，完整性检查返回 `ok`，外键检查无结果。完整性检查会读全库，宜在维护窗口执行。
4. 如需回退，停服并恢复配套的旧库、桶快照及旧程序。不要直接降低 `user_version`。如果升级后已经接收写入，回滚前先保存这些变更。

```sh
# 停服后备份，目录名不要复用
backup="picplat-backup-$(date +%Y%m%d-%H%M%S)"
mkdir -m 700 "$backup" || exit 1
for db in data/picplat-catalog.sqlite data/picplat-transcode.sqlite data/picplat-stats.sqlite; do
  if test -f "$db"; then
    sqlite3 -readonly "$db" ".backup '$backup/$(basename "$db")'" || exit 1
  fi
done
sqlite3 -readonly "$backup/picplat-catalog.sqlite" 'SELECT count(*) FROM media;'

# 新版启动后核验
sqlite3 -readonly data/picplat-catalog.sqlite \
  'PRAGMA user_version; PRAGMA auto_vacuum; PRAGMA integrity_check; PRAGMA foreign_key_check; SELECT count(*) FROM media;'
```

- 已完成初始化的 v1 目录直接本地升级。图片专用旧表会补齐媒体类型和时长。v2 试验版没有保存标签位置，升级时按旧标签 ID 排列。该版本的初始化状态不确定，首次连接 S3 时会核对清单。
- 本地表版本与 S3 导入完成标记分开记录。未配置 S3 时可以先升级表，配置后再完成导入。导入完成后，日常重启不会逐条读取清单。直接向桶里添加对象不会自动发布。
- 应用使用随 Rust 依赖编译的 SQLite。手工检查 v6 建议使用启用 FTS5 的 SQLite 3.43 或更高版本。请通过 API 改动数据，以便同时维护搜索索引和 S3 恢复清单。

### 更早的对象键目录与重建

- 只有 `media.key` 的早期版本会暂存旧目录，首次启动需列举专用桶、读取旧图并写入新的 blob 和清单。预留带宽与额外桶容量，旧分片需重新发起。优先保留手动改名、标签、时间和审核状态，旧名等于键尾时只解析一次 `UUID-文件名`。历史附件以下载方式兼容。
- 这些历史记录默认为 `unlisted`，没有管理令牌。旧 `/i/{key}` 和 `/v/{key}` 别名仍受审核和下架检查。旧对象留作回滚备份，可能含 EXIF，请保持私有。导入写入 `_media/.initialized` 后才清理暂存表。中断后可继续。
- **从桶重建**时先停服、备份，将 `CATALOG_DB_PATH` 指向全新文件，用原桶启动。保留 `_media/.initialized`，避免重新导入已下架的历史对象。清单可恢复 ID、显示名、可见性、标签、令牌哈希、审核状态和旧链接。集合、互动、举报及分片会话仅保存在原目录库，统计和转码队列使用各自的数据库。

### 性能、保留策略和空间回收

- 目录使用 WAL、一个写连接和最多四个只读连接。写连接使用 `synchronous=NORMAL`，断电或系统崩溃可能丢失最近已提交的事务。SQLite 与 S3 之间没有跨系统事务，请保留一致的备份。
- 时间排序使用 `(created_at,id)` 游标，按大小排序使用文件大小索引，标签精确匹配区分大小写。公开且通过审核的记录才进入 FTS5 三元组索引。`q` 沿用 SQLite 的 ASCII 大小写折叠和字面子串语义，少于三个字符时可能扫描公开目录。高频匹配优先按所选顺序读够一页。每页转码状态使用一次批量查询。
- 删除媒体会级联清理举报和标签关联，最后一条关联消失时清理标签。升级会丢弃已删除媒体的孤立举报。仍存在的媒体保留所有举报，未设置自动过期。
- 后端兼容路径的分片会话从创建起有效 24 小时。配置 S3 后，启动及每小时分批中止过期上传并删除临时对象，远端失败时保留本地记录重试。仍需配置桶生命周期规则，用来处理本地记录丢失等情况。
- 启用访问统计后，按媒体累计并单独保存全站历史总数。配置 S3 并完成目录恢复后，启动及每 24 小时清理已删除媒体的统计明细，全站总数保持不变。统计和转码库的空闲页可供后续写入复用。
- 目录启动及每小时最多增量回收 256 个空闲页，并执行被动 WAL 检查点。长时间读事务可能延迟文件缩小。用 `PRAGMA freelist_count;` 和 `PRAGMA page_size;` 查看可复用空间。大批量删除后如需立即收缩，可在备份、停服、确认磁盘余量后执行 `sqlite3 data/picplat-catalog.sqlite 'VACUUM;'`。

## 代码边界

- `src/storage.rs` 通过 `object_store` 的 ObjectStore、Signer 和 BufReader 提供 Range、流、复制、签名 GET 与删除。AWS SDK 共用同一凭据链，负责签名 PUT、分片控制、校验 HEAD 和元数据。按需图片处理使用可寻址 Range reader，兼容路径的 FFmpeg 视频首帧及审核钩子使用短效签名 GET。
- `src/catalog.rs` 和 `src/catalog/` 管理全部 SQLite 连接、表结构、迁移与查询。目录、访问统计和缩略图任务分别使用 `CatalogStore`、`AccessStore` 和 `JobStore`。三个文件路径保持独立，目录原地升级至 v4，无需搬库或重导数据。
- `stats` 聚合访问事件，`transcode` 调度缩略图，`moderation` 调用审核钩子。统计清理通过目录接口分批核对媒体 ID，仅删除失效明细，保留历史总量。队列重启时恢复执行中的任务。
- `keys` 定义对象键和保留前缀，`storage` 负责 S3 请求、清单编解码及旧对象元数据。`recovery` 通过这些接口协调桶导入和目录检查点。`links` 管理公开 URL、签名和防盗链，`watermark` 供直链、变体和缩略图共用。
- `web/src/api.ts` 管理 HTTP 路径、令牌请求和传输，`lib` 负责本地持久化与校验，`hooks` 编排状态，`components` 处理输入和通知。分片续传保留原有本地键，只保存会话 ID，恢复时向服务器读取块大小和已完成分片。
- Playwright 的旧库构造和库内断言集中在 `e2e/catalog.ts`。修改存储布局时同步检查迁移、回收、重启与回执管理用例。

## 验证

```sh
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
bun run build
bunx tsc --noEmit
bunx playwright install chromium
bun run e2e
```

Playwright 使用临时目录、独立 SQLite 和本地私有 S3 模拟器。PWA 只缓存静态应用壳，离线可选文件，联网后手动上传。失败队列保存在 IndexedDB，清空队列不会删除服务器上的 media。完整的本地历史和管理界面见 [路线图](ROADMAP.md)。

### 10 万行实测

在同一台 Linux 机器（4 个可用 CPU、约 8 GiB 内存）上，用 Rust release 和内置 SQLite 3.46.0 比较 `9dd8a8d` 与 v3。两次都先生成相同的紧凑 v1 文件，含 10 万条媒体、10 万个独立 blob，每条媒体 3 个标签，其中 73,846 条可公开检索。下表是 `CatalogStore::list` 和 `get` 的耗时中位数，包括 Rust 行解码。每组预热 3 次，列表每页 40 条、测 21 次，详情测 1,001 次。10 组返回内容和游标摘要均一致。

| 查询 | v1（ms） | v3（ms） |
| --- | ---: | ---: |
| 最新首页 | 0.292 | 0.247 |
| 第 60,000 条之后的游标页 | 6.417 | 0.256 |
| 最大文件首页 | 135.803 | 0.322 |
| 文件名子串 `q=aurora` | 110.206 | 0.341 |
| 高频子串 `q=photo` | 0.287 | 0.429 |
| 标签子串 `q=tag-0123` | 110.634 | 2.239 |
| 两字无命中 `q=没有` | 109.421 | 36.487 |
| 精确标签 `tag=tag-0123` | 89.743 | 0.141 |
| 高频标签 `tag=旅行` | 0.308 | 0.294 |
| 按 ID 读详情 | 0.024 | 0.009 |

本次打开旧库并升级用时 6.60 秒。检查点后主库从 75.40 MiB 缩至 67.35 MiB（含全文索引），减少 10.7%。实际大小会随文件名、标签和公开比例变化。另在副本上删除 9 万条媒体和零引用 blob，再执行一次增量回收和检查点，文件缩小 256 页（1 MiB），剩余空闲页可继续复用。

高频词的匹配量探测有额外耗时。另加 10 万条已完成的缩略图任务，以本机 HTTP 长连接测试完整响应，旧、新、新、旧各跑一轮，每个请求预热 5 次、测 101 次。`/api/media?q=photo` 的中位数从 2.00–2.22 ms 降到 1.29–1.31 ms，图库首页从 1.97–2.13 ms 降到 1.15–1.30 ms。该测试包含批量转码状态查询和 JSON 组装，未经过公网或 CDN。

以下命令复现目录基准，需预留编译及临时数据库空间。旧版使用独立源码和构建目录，两个版本的 `result` 行可直接比较。

```sh
mkdir -p target
bench=$(mktemp -d "$PWD/target/catalog-bench.XXXXXX")
export TMPDIR="$bench"
cargo test --locked --release catalog_benchmark -- --ignored --nocapture
git archive 9dd8a8d Cargo.toml Cargo.lock src | tar -x -C "$bench"
cp src/catalog/benchmark.rs src/catalog/v1.sql "$bench/src/catalog/"
printf '\n#[cfg(test)]\n#[path = "benchmark.rs"]\nmod benchmark;\n' >> "$bench/src/catalog/search.rs"
cargo test --locked --release --manifest-path "$bench/Cargo.toml" --target-dir "$bench/build" \
  catalog_benchmark -- --ignored --nocapture
```
