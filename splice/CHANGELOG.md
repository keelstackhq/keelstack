# Changelog

All notable changes to splice. The format follows [Keep a Changelog](https://keepachangelog.com/).

## Unreleased

## 0.34.0 - 2026-12-29

## 0.33.0 - 2026-12-29

## 0.32.0 - 2026-12-28

## 0.31.0 - 2026-12-25

## 0.30.0 - 2026-12-23

## 0.29.0 - 2026-12-18

## 0.28.0 - 2026-12-14

## 0.27.2 - 2026-12-09

- `splice diff --json` lists the migrations `update` would run in a `migrations` key.
- Test helpers and the launcher and action node tests no longer leave files in `TMPDIR`; `leaves_no_temp_dir` and a node leak test guard it.
- `splice diff` prints `update runs migrations: V` in human output; docs and tests cover the `migrations` key and migration removals.

## 0.27.1 - 2026-12-08

## 0.27.0 - 2026-12-01

- `splice update` warns when a legacy lock's commit differs from the legacy tag's commit it repoints to; tests for `is_install_cmd` chains and the missing-directory post skip.
