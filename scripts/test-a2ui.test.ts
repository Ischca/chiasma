import { describe, expect, it } from "bun:test";
import {
  formatA2UIUserActionMessage,
  parseA2UIActionBlock,
  parseA2UIBlock,
  readStringList,
  resolveA2UIText,
  resolveActionContext,
  setA2UIDataPath,
} from "../src/lib/a2ui";

describe("A2UI protocol parser & data model", () => {
  it("parses standard v0.8 JSONL stream with surfaceUpdate, dataModelUpdate, and beginRendering", () => {
    const raw = [
      JSON.stringify({
        surfaceUpdate: {
          surfaceId: "deploy-confirm",
          components: [
            { id: "root", component: { Card: { title: "デプロイ確認", child: "col" } } },
            { id: "col", component: { Column: { children: ["msg", "env", "btn"] } } },
            { id: "msg", component: { Text: { text: { path: "/summary" }, usageHint: "body" } } },
            {
              id: "env",
              component: {
                ChoicePicker: {
                  label: "環境",
                  value: { path: "/env" },
                  options: [
                    { label: "Staging", value: "staging" },
                    { label: "Production", value: "prod" },
                  ],
                },
              },
            },
            {
              id: "btn",
              component: {
                Button: {
                  label: "実行する",
                  variant: "primary",
                  action: { name: "confirm_deploy", context: { target: { path: "/env" } } },
                },
              },
            },
          ],
        },
      }),
      JSON.stringify({
        dataModelUpdate: {
          surfaceId: "deploy-confirm",
          path: "/",
          contents: { summary: { literalString: "2件の変更を反映します" }, env: "staging" },
        },
      }),
      JSON.stringify({ beginRendering: { surfaceId: "deploy-confirm", root: "root" } }),
    ].join("\n");

    const parsed = parseA2UIBlock(raw);
    expect(parsed.surfaces.length).toBe(1);
    const s = parsed.surfaces[0];
    expect(s?.surfaceId).toBe("deploy-confirm");
    expect(s?.root).toBe("root");
    expect(resolveA2UIText(s?.components["msg"]?.props["text"], s?.dataModel ?? {})).toBe(
      "2件の変更を反映します"
    );
    expect(resolveActionContext(s?.components["btn"]?.action?.context ?? {}, s?.dataModel ?? {})).toEqual({
      target: "staging",
    });
  });

  it("parses shorthand single JSON and ignores incomplete trailing streaming lines", () => {
    const raw = [
      JSON.stringify({
        surfaceId: "s1",
        root: "r1",
        dataModel: { count: 3 },
        components: [{ id: "r1", component: "Text", text: "合計 ${/count} 件" }],
      }),
      '{"dataModelUpdate":{"surfaceId":"s1","path":"/count"',
    ].join("\n");

    const parsed = parseA2UIBlock(raw);
    expect(parsed.surfaces.length).toBe(1);
    const s = parsed.surfaces[0];
    expect(resolveA2UIText(s?.components["r1"]?.props["text"], s?.dataModel ?? {})).toBe("合計 3 件");
  });

  it("updates nested dataModel paths and roundtrips a2ui-action receipts", () => {
    const updated = setA2UIDataPath({}, "/user/email", "dev@example.com");
    expect(updated).toEqual({ user: { email: "dev@example.com" } });

    const msg = formatA2UIUserActionMessage("保存して続行", {
      name: "save_form",
      surfaceId: "form-1",
      sourceComponentId: "submit-btn",
      timestamp: "2026-11-29T08:00:00.000Z",
      context: { step: 2 },
      dataModel: updated,
    });
    const inner = msg.split("```a2ui-action\n")[1]?.split("\n```")[0] ?? "";
    const receipt = parseA2UIActionBlock(inner);
    expect(receipt?.label).toBe("保存して続行");
    expect(receipt?.payload.name).toBe("save_form");
    expect(receipt?.payload.dataModel).toEqual({ user: { email: "dev@example.com" } });
  });

  it("normalizes v0.8 explicitList, Progress, array action.context, and valueMap adjacency lists", () => {
    const raw = [
      JSON.stringify({
        surfaceUpdate: {
          surfaceId: "v08-dialect",
          components: [
            {
              id: "col",
              component: { Column: { children: { explicitList: ["prog", "tabs", "btn"] } } },
            },
            { id: "prog", component: { Progress: { label: "進捗", value: 80, max: 100 } } },
            {
              id: "tabs",
              component: {
                Tabs: { tabItems: [{ title: "T1", child: "prog" }] },
              },
            },
            {
              id: "btn",
              component: {
                Button: {
                  label: "確定",
                  action: {
                    name: "confirm",
                    context: [
                      { key: "env", value: { path: "/deploy/env" } },
                      { key: "canary", value: { path: "/deploy/canary" } },
                      { key: "ok", value: { path: "/deploy/ok" } },
                    ],
                  },
                },
              },
            },
          ],
        },
      }),
      JSON.stringify({
        dataModelUpdate: {
          surfaceId: "v08-dialect",
          contents: [
            {
              key: "deploy",
              valueMap: [
                { key: "env", valueString: "Production" },
                { key: "canary", valueNumber: 25 },
                { key: "ok", valueBoolean: true },
              ],
            },
          ],
        },
      }),
      JSON.stringify({ beginRendering: { surfaceId: "v08-dialect", root: "col" } }),
    ].join("\n");

    const parsed = parseA2UIBlock(raw);
    expect(parsed.surfaces.length).toBe(1);
    const s = parsed.surfaces[0];
    expect(readStringList(s?.components["col"]?.props["children"])).toEqual(["prog", "tabs", "btn"]);
    expect(s?.components["prog"]?.kind).toBe("ProgressBar");
    expect(resolveActionContext(s?.components["btn"]?.action?.context ?? {}, s?.dataModel ?? {})).toEqual({
      env: "Production",
      canary: 25,
      ok: true,
    });
  });
});
