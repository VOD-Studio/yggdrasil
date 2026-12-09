# Yggdrasil 仓库约定

Yggdrasil 是自托管博客、内容管理后台和知识笔记站。服务端用 Rust、Axum、Askama 和 PostgreSQL，逐页输出 HTML。交互按页面或按功能加载小型 TypeScript 模块。UI 文案、文档、代码注释和提交摘要使用中文。

## 入口与运行

- 程序入口为 src/main.rs，启动与路由组装在 src/startup.rs。启动顺序为日志、数据库与迁移、配置播种、管理员同步、资源校验、后台任务、HTTP 服务。请求由 Axum 路由和中间件处理。服务支持优雅退出，日志与代码流会随之收尾。
- 页面指向 src/web/ 下的处理函数。Askama 模板在 templates/，其中 pages/ 和 admin/ 按功能组织，layouts/ 保存文档外壳，components/ 保存跨页面共用的宏与片段。模板引用使用相对 templates/ 的路径。向模板提供已有领域数据或专用展示投影，保留 HTML 的语义、ARIA、键盘交互、首屏样式和动效。src/routes.rs 生成链接并匹配尾斜杠，模板使用普通 <a href>，浏览器保留历史和跨文档转场。
- src/api/ 承载 JSON 接口与服务。src/api/web.rs 和子模块注册 2.0 使用的 POST 协议。路径、字段、错误编码和 Cookie 与当前调用方保持一致。认证或权限检查显式接收请求头；src/auth/session.rs 解析 Cookie，src/api/auth.rs 验证会话。后台入口用中间件保护，写入经同源 CSRF 校验。
- /mcp 是 Streamable HTTP。工具由 src/mcp/tools/ 注册，按令牌作用域和笔记本授权判定。代码运行器经现有 Docker 隔离，默认无网络、只读根文件系统并移除 capabilities。发布、部署和主备切换按 docs/双机主备/ 操作。
- 会话 token 为 UUID，数据库保存 SHA-256。MCP 令牌加密依赖 MCP_TOKEN_ENC_KEY。实体与公开 DTO 在 src/models/。随记、主题笔记、公开版、知识库版和笔记本编排的共享规则在 src/notes/，页面、HTTP 接口和 MCP 传入各自的访问身份。图像以 content_hash 关联引用。

## 数据、缓存与资源

- 数据通过 src/db/ 中的连接池访问。新增迁移时同步添加 migrations/NNN_description.sql 和 src/db/migrate.rs 的记录，保持升序、连续、单事务和 advisory lock。回归库只能用脚本创建的隔离数据库。
- 设置由数据库保存。环境变量只为缺失值播种，随后以面板值为准。标有需重启的设置由 src/config.rs 读取启动快照。默认监听 127.0.0.1:8080。必需 DATABASE_URL，管理员启动同步用 ADMIN_USERNAME、ADMIN_EMAIL、ADMIN_PASSWORD。
- 写入时失效相关 moka 条目及 HTML 世代号。跨实例通过 LISTEN ygg_content_changed，按当前白名单清理 EdgeOne。SSR 缓存只供指定匿名、无查询串、无 Cookie 的公开页。/notes、笔记本及笔记详情按请求识别站长，禁止共享缓存。匿名白名单页可按站点配置带 s-maxage；静态与动态响应各自处理压缩。
- 资源根为 YGG_SITE_ROOT，默认是可执行文件旁的 public/。正式包使用 public/release-manifest.json 中的内容摘要和尺寸。公共脚本、样式及按需库的新入口应登记在 src/static_assets.rs 的 ALL。模板用 static_assets::url，TS 用 @yggdrasil/shared 的 assetUrl。当前版本的固定地址可以 immutable，其他地址按缓存策略校验。可设置 YGG_PREVIOUS_PUBLIC_DIR 让上一份原生发布的页面继续按原摘要加载资源。
- 站点样式由 input.css 生成，后台和图鉴使用 input-admin.css 生成的第二份样式。站长在公开笔记就地编辑时按需声明后台样式。保持 CSS 导入顺序、text-autospace 和动态数字的 tabular-nums。
- Markdown 经 pulldown-cmark 和清理器生成已渲染的 HTML 和目录。KaTeX/mhchem 和 Mermaid 在服务端渲染。修改 physics 宏时同步 src/api/katex.rs 和 libs/tiptap-editor/src/math.ts，并运行两端现有用例。
- libs/ 是 Bun workspace。站点脚本位于 libs/yggdrasil-core/src/，按公开页面、后台功能、公开外壳和共享交互组织。libs/yggdrasil-core/entries.json 登记独立脚本的输出名和源码路径，供 Vite 和 Rust 共用。浏览器编辑器、评论编辑器、终端和灯箱按需下载。图鉴服务端清单在 src/web/showcase/，预览脚本在 libs/yggdrasil-core/src/pages/showcase/，使用本地状态并在离页时清理实例。public/ 中的图标、图片等静态文件随源码跟踪，生成的 JS、CSS、源映射、字体副本、rustdoc、清单与 .br 不提交。图标和动效的生成命令见 libs/shared/package.json。

## 开发与验收

- 使用 Bun 和仓库锁文件，前端不新增 Node.js 或 pnpm 依赖。Bun 版本见 libs/package.json。TypeScript 开启严格检查，由 Biome 格式化，使用两空格、单引号、分号和 kebab-case 文件名。Cargo 锁定版本，Rust 使用 rustfmt 默认风格。
- make dev 使用本地 public/，先构建增量资源，再运行原生服务。另开终端运行 make dev-assets 可刷新前端。make build 生成含 server、public/、rustdoc 和 Brotli 的发布目录 target/release-dist。make build-linux 为 x86_64 musl 构建。发布时保持程序与 public/ 配套。
- make test 与 make lint 运行 Rust 和 TS 检查。make test-databases 在独立 PostgreSQL 容器中测试迁移、写入、MCP、笔记和备份。Rust 单元测试与源码同目录，数据库集成用例标记 #[ignore]，测试入口会自动枚举。新用例维护数据与权限的原有边界。
- make regression-build 后执行 make test-browser BROWSER_SUITE=smoke、auth、public-shell、public-rpc、changelog、writing-guide、admin、notes、backup、runner、slash、lightbox 或 showcase。用 REGRESSION_RELEASE_DIR 可指定正式包。导航与界面变更应检查直达、前进后退、移动端、浅色深色和减少动态效果。
- make test-release 检查正式包的页面、零应用 WASM、资源、缓存和上一版兼容。性能用 make bench-http、make bench-browser 及 make bench-markdown，在同机用 BENCH_TARGETS=dirA,dirB 做 A/B。
- 修改可见布局遵循 docs/界面设计规范.md。每完成并验证一个功能单元就以 type(scope): 中文摘要 单独提交。仅在用户要求时推送。
