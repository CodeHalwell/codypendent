import js from "@eslint/js";
import ts from "@typescript-eslint/eslint-plugin";
import { defineConfig } from "eslint/config";

export default defineConfig({
  files: ["src/**/*.{ts,tsx}", "test/**/*.{ts,tsx}"],
  extends: [js.configs.recommended, ts.configs["flat/recommended"]],
  languageOptions: { ecmaVersion: 2022 },
  rules: {
    "@typescript-eslint/no-explicit-any": "error",
    "@typescript-eslint/no-unused-vars": [
      "error",
      { argsIgnorePattern: "^_", varsIgnorePattern: "^_" },
    ],
    "@typescript-eslint/explicit-module-boundary-types": "off",
    // The DaemonClient uses the standard typed-EventEmitter idiom: an interface
    // of the same name declares strongly-typed on/once/off/emit overloads that
    // merge onto the class. This is safe and intentional here.
    "@typescript-eslint/no-unsafe-declaration-merging": "off",
    eqeqeq: ["error", "smart"],
    "no-console": "off",
  },
});
