# Spec Delta

## MODIFIED Requirements

### Requirement: 主视图导航

系统 SHALL 提供今日、羊毛、灵感、流程、装备五个主视图，并允许用户用键盘在视图之间切换，所有核心操作 MUST 无需鼠标即可完成。

#### Scenario: 键盘切换视图
- **WHEN** 用户按下 2
- **THEN** 界面切换到羊毛视图

#### Scenario: 键盘切换装备视图
- **WHEN** 用户按下 5
- **THEN** 界面切换到装备视图

#### Scenario: Tab 循环五个视图
- **WHEN** 用户在装备视图按 Tab
- **THEN** 界面回到今日视图，五个视图按顺序循环

#### Scenario: 键盘操作优先
- **WHEN** 用户只使用方向键、回车与空格
- **THEN** 可以完成浏览条目、领取额度与记录灵感
