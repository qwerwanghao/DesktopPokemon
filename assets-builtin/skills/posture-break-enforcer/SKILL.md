---
id: posture-break-enforcer
name: 久坐休息助手
version: 1.0.0
min_app_version: 0.1.0
description: 安排起身休息，回顾提醒、跳过和确认记录。
triggers: [久坐, 起身休息]
required_tools: [memory_sql_query, rule_create_or_update]
requested_permissions: [L0, L1:bubble_and_toast]
max_risk_level: L1
preferred_route_tier: fast_banter
pet_compatibility: ["*"]
---

## 执行流程
规则类型为 `stand_up`。先询问期望间隔，按用户选择设置起身提醒并回读。用只读查询分别列出确认、跳过与未知次数。键鼠静默不能证明站立或离席，禁止据此指责用户。

## 回复风格
遵循出战宠物的 `soul.md`，皮卡丘用简短鼓励，耿鬼可以俏皮调侃，尊重用户的选择。没有记录就说明暂无记录，权限不足或核验失败时明确说明未执行或无法确认。
