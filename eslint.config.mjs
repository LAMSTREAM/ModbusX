import { defineConfig } from 'eslint/config'
import tseslint from '@electron-toolkit/eslint-config-ts'
import eslintConfigPrettier from '@electron-toolkit/eslint-config-prettier'
import eslintPluginReact from 'eslint-plugin-react'
import eslintPluginReactHooks from 'eslint-plugin-react-hooks'
import eslintPluginReactRefresh from 'eslint-plugin-react-refresh'

export default defineConfig(
  { ignores: ['**/node_modules', '**/dist', '**/out'] },
  tseslint.configs.recommended,
  eslintPluginReact.configs.flat.recommended,
  eslintPluginReact.configs.flat['jsx-runtime'],
  {
    settings: {
      react: {
        version: 'detect'
      }
    }
  },
  {
    files: ['**/*.{ts,tsx}'],
    plugins: {
      'react-hooks': eslintPluginReactHooks,
      'react-refresh': eslintPluginReactRefresh
    },
    rules: {
      // Preserve the existing Hooks checks. React Compiler is not enabled here;
      // its additional rules are included in the plugin's newer recommended set.
      'react-hooks/rules-of-hooks': 'error',
      'react-hooks/exhaustive-deps': 'warn',
      ...eslintPluginReactRefresh.configs.vite.rules,
      'prettier/prettier': ['error', { endOfLine: 'auto' }],
      '@typescript-eslint/explicit-function-return-type': 'off',
      // Redundant in a TypeScript codebase: props are validated by the compiler,
      // and eslint-plugin-react cannot see the type argument on
      // `memo<Props>(...)`, so it reported every prop of RegisterBlock as
      // missing validation.
      'react/prop-types': 'off'
    }
  },
  {
    // Node verification tooling (the CDP gate scripts and the Modbus
    // simulator). Plain CommonJS/ESM JavaScript, not app code: the
    // TypeScript-flavoured rules from the recommended set do not apply, and
    // requiring return-type annotations in a .js file is meaningless.
    files: ['scripts/**/*.js'],
    rules: {
      '@typescript-eslint/explicit-function-return-type': 'off',
      '@typescript-eslint/no-require-imports': 'off'
    }
  },
  {
    // Vendored shadcn/ui primitives. They export a component alongside its
    // `cva()` variants (`Button` + `buttonVariants`, `ToggleGroup` +
    // `toggleGroupVariants`, ...), which react-refresh flags as a mixed export.
    // Its `allowConstantExport` escape hatch does not cover a call expression,
    // so the rule has to be off for these files. Scoped to components/ui only —
    // our own components still get the check.
    files: ['src/renderer/src/components/ui/**'],
    rules: {
      'react-refresh/only-export-components': 'off'
    }
  },
  eslintConfigPrettier
)
