---
task_id: e9-info-query-v1
stage: TASK-05
author: 知识沉淀师
date: 2026-12-25
run_mode: manual
---

# 知识沉淀摘要：e9-info-query-v1

- **主产物**：`E:/WorkSpace/Rust/e9-info/artifacts/knowledge/e9-info-query-v1.md`（新建；全局知识目录）
- **方法**：调用 `knowledge-distillation` skill（信息收集 → 筛选提炼 → 分类组织 → 结构化输出）；未手写替代
- **来源产物**：`01-requirement/requirement-report.md`、`02-design/{tech-design,execution-plan}.md`、`03-code/{change-report,review-report,api-docs,fixtures-source,e2e-checklist-draft}.md`、`04-e2e/{test-report,added-cases}.md`、`analysis/har-modeling-api-catalog.md`
- **章节结构**：需求澄清要点 / 技术方案决策 / 可复用模式 / 代码踩坑 / E2E 经验 / 流程改进（共 6 节）
- **去重结论**：与 `artifacts/knowledge/e9-login-v1.md` 做内容比对——该文件已覆盖 E9 登录六步/RSA/会话 Cookie/重定向、GPUI 基础组件用法（Input/BGRA/入口）、keyring/cookie_store/TLS 细节、run_env_core 守卫、mock 注入模式、流程改进通用条目；本次仅沉淀新增知识（WeaTable 两段式、条件元数据四形态、ByPage columns_hint、Referer 隔离、155 条静态目录、掩码边界与 CR-001、钻取模型、工作台状态机、测试/人工门禁经验），无重复建章，未修改 `e9-login-v1.md`。
- **关键内容**：CR-001 嵌套 JSON 单元格掩码漏洞及修复；只读边界（排除 getAuthList/saveCondition/getDataShowOperation）；Referer `/wui/engine.html` 与登录 `/wui/index.html` 隔离；WeaTable 入口 key 四形态；ByPage 回退建列；测试分层（91 新增 / 194 passed / 1 ignored）；真实 E9 E2E 为人工门禁 not-run。
- **写入方式**：新建文件（此前不存在），未覆盖/删除既有条目。
