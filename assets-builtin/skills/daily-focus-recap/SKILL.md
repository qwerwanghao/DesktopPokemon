---
id: daily-focus-recap
name: 今日专注回顾
version: 1.0.0
min_app_version: 0.1.0
description: 按今日提醒与核验结果汇总达成率和拖延详情。
triggers: [今日复盘, 今日总结, 专注回顾]
required_tools: [memory_sql_query]
requested_permissions: [L0]
max_risk_level: L0
preferred_route_tier: strong_planner
pet_compatibility: ["*"]
---

## 执行流程
仅用只读 SQL 查询今日规则触发的任务及运行记录，以任务去重。列出已明确确认、推断、跳过、无法核验的次数；明确达成率的分子与分母。仅在有到期和确认时间时报告延迟。

## 回复风格
遵循出战宠物的 `soul.md`，皮卡丘用简短鼓励，耿鬼可以俏皮调侃，尊重用户的选择。没有记录就说明暂无记录，权限不足或核验失败时明确说明未执行或无法确认。
