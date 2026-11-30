import eslint from "@eslint/js";
import tseslint from "typescript-eslint";
import eslintComments from "@eslint-community/eslint-plugin-eslint-comments/configs";

export default tseslint.config(
  {
    ignores: [
      "dist/**",
      "node_modules/**",
      "target/**",
      "src-tauri/**",
      "crates/**",
      "scripts/**",
      "eslint.config.mjs",
      "vite.config.ts",
    ],
  },
  eslint.configs.recommended,
  ...tseslint.configs.strictTypeChecked,
  eslintComments.recommended,
  {
    languageOptions: {
      parserOptions: {
        projectService: true,
        tsconfigRootDir: import.meta.dirname,
      },
    },
    linterOptions: {
      // 不要になった eslint-disable の放置をエラー化
      reportUnusedDisableDirectives: "error",
    },
    rules: {
      // 1. 複雑度と行数（構造破綻はError、行数はWarnで圧縮ハックを防止）
      complexity: ["error", { max: 12 }],
      "max-depth": ["error", { max: 3 }],
      "max-params": ["warn", { max: 4 }],
      "max-lines": ["warn", { max: 500, skipBlankLines: true, skipComments: true }],
      "max-lines-per-function": ["warn", { max: 80, skipBlankLines: true, skipComments: true }],

      // 2. 型ごまかし・非同期エラー握りつぶしの禁止
      "@typescript-eslint/no-explicit-any": "error",
      "@typescript-eslint/no-non-null-assertion": "error",
      "@typescript-eslint/consistent-type-assertions": [
        "error",
        { assertionStyle: "never" },
      ],
      "@typescript-eslint/switch-exhaustiveness-check": "error",
      "@typescript-eslint/no-floating-promises": "error",
      "@typescript-eslint/no-unused-vars": [
        "error",
        { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
      ],
      "@typescript-eslint/restrict-template-expressions": [
        "error",
        { allowNumber: true, allowBoolean: true },
      ],
      "@typescript-eslint/no-confusing-void-expression": [
        "error",
        { ignoreArrowShorthand: true },
      ],
      "@typescript-eslint/no-misused-promises": [
        "error",
        { checksVoidReturn: { attributes: false } },
      ],

      // 3. 無視コメントの乱用防止（理由の記述を必須化）
      "@typescript-eslint/ban-ts-comment": [
        "error",
        {
          "ts-expect-error": "allow-with-description",
          "ts-ignore": true,
          "ts-nocheck": true,
          minimumDescriptionLength: 10,
        },
      ],
      "@eslint-community/eslint-comments/require-description": "error",

      // 4. トークン浪費を招くバレルファイルと暗黙依存の禁止
      "no-restricted-syntax": [
        "error",
        {
          selector: "ExportAllDeclaration",
          message:
            "export *（バレルファイル）は禁止です。定義元から直接importするか個別exportしてください。",
        },
      ],
      "no-restricted-properties": [
        "error",
        {
          object: "process",
          property: "env",
          message:
            "process.env の直接参照は禁止です。設定モジュールで検証して引数注入してください。",
        },
      ],
    },
  },
  // 設定ロード層のみ process.env 参照を許可
  {
    files: ["src/config/**/*.ts", "*.config.*"],
    rules: {
      "no-restricted-properties": "off",
    },
  },
  // テストファイルは行数制限とモック用型アサーションを緩和
  {
    files: ["**/*.test.ts", "**/*.spec.ts", "**/*.test.tsx"],
    rules: {
      "max-lines": "off",
      "max-lines-per-function": "off",
      "@typescript-eslint/consistent-type-assertions": "off",
    },
  }
);
