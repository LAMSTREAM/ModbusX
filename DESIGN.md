# Design

## Source of truth

- Status: Active
- Last refreshed: 2026-12-04
- Primary product surfaces: ModbusX desktop debugger, connection/request controls, settings and logs.
- Evidence reviewed: `SettingsBar.tsx`, `CommandBar.tsx`, `TitleBar.tsx`, `DataMonitor.tsx`, `RegisterBlock.tsx`, `LogPane.tsx`, `lib/ui-density.ts`, `assets/main.css`, `hooks/useTheme.ts`, `src/main/index.ts`.
- User constraints: preserve the data block area, collapse logs by default, compact margins, icon-only settings, a Light/Dark/System theme dropdown, and configurable auto-read interval defaulting to 1000 ms. Connection timeout defaults to 1000 ms. Prevent inline errors from breaking alignment. No external visual reference supplied.

## Brand

- Personality: quiet, precise desktop instrument for technical work.
- Trust signals: readable connection state, explicit parameter units, visible validation and operation failures.
- Avoid: decorative dashboards, gradients, extra navigation and competing primary actions.

## Product goals

- Goals: keep frequent connection/request actions visible and keep their positions stable during errors.
- Non-goals: changing register blocks, data formats, selection or transport behavior. Polling retains its existing busy guard and uses the configured interval.
- Success signals: valid and invalid input produce identical control/grid positions; logs start collapsed; infrequent settings remain keyboard accessible.

## Personas and jobs

- Primary personas: engineers debugging serial and TCP Modbus devices.
- User jobs: connect, set a function/address/count, read or write, inspect values and diagnose failures.
- Key contexts of use: dense desktop windows, repeated requests and intermittent device failures.

## Information architecture

- Primary navigation: one debugger screen; Settings is an in-app modal popover, without a new Electron window or IPC.
- Core routes/screens: title bar, connection row, request row, status strip, existing data monitor, collapsible logs.
- Content hierarchy: connection endpoint and status first, request parameters/actions second, data monitor as the main workspace.
- Connection parameters stay on the main screen in one compact row: mode, slave ID, timeout, the selected transport's fields, and Connect. RTU shows serial port, baud and the existing framing summary/popover; TCP shows host/IP and port. The latest user direction supersedes showing both transports simultaneously. Switching modes preserves each transport's stored values. Serial enumeration runs when RTU is selected.
- Settings: icon-only trigger; Light/Dark/System theme dropdown, auto-read interval (default 1000 ms), and address base. Connection timeout defaults to 1000 ms on the main screen. Changes persist automatically; missing/invalid saved polling intervals fall back to 1000 ms.
- Baud rate: retain the original scrollable single-column Select with common presets (1200, 2400, 4800, 9600, 19200, 38400, 57600, 115200). Show a custom positive-integer input directly below the options; Enter applies it, without a Custom button or a second popup. Tab from an option focuses the input. Retain the 96px control width and all saved non-preset rates. Dismissing without applying preserves the previous value; invalid drafts never reach connection settings.

## Design principles

- Keep the data monitor and memoized register subtree unchanged.
- Use explicit grid columns and top alignment for controls; errors never live inside individual field columns.
- Reserve one fixed-height, scrollable status strip for validation and runtime failures. Keep full text accessible and associate invalid fields with it.
- Tradeoffs: the main screen shows only the selected transport's configuration to retain the original compact single-row layout. Logs start collapsed each launch, including with old saved configurations.

## Visual language

- Color: existing semantic palette, action for requests, destructive for failures, success for connected/auto states.
- Typography: system sans for labels, existing monospace for protocol values.
- Spacing/layout rhythm: retain 36px controls; 8px page margins, panel spacing and control-row padding/gaps; 28px reserved status strip. Keep the data monitor's internal spacing unchanged.
- Shape/radius/elevation: existing rounded panels and controls; elevation only for the settings overlay.
- Motion: existing lightweight control feedback; no layout animation for errors.
- Imagery/iconography: existing BrandMark and lucide icons, with accessible labels for icon controls.

## Components

- Existing components to reuse: Button, Input, Label, Select, Popover, DataMonitor and LogPane.
- New/changed components: AppSettings; top-level composition; connection/request layout and reserved status strip.
- Variants and states: RTU/TCP endpoint fields; standard/custom function; connected/disconnected/busy; valid/invalid; settings open/closed.
- Entering Custom clears the function field and shows its placeholder without an error. Empty custom codes disable execution and pause auto-read; typed values receive normal validation.
- Slave ID, timeout, address (HEX/DEC) and count share StepperInput with the same thin HEX-style chevrons, visible only on hover, and ArrowUp/ArrowDown support. The latest user-approved fallback uses these shared arrow controls for identical appearance and behavior; native number-input arrows are suppressed. Each click/key steps by one within the field's bounds: slave ID 0–255, timeout from 0, address within the base-adjusted 16-bit range, count from 1. Retain existing request validation, connected/busy disabling, input sizes and row alignment.
- Token/component ownership: main.css owns palette; ui-density.ts owns control overrides; vendored ui primitives remain untouched.

## Accessibility

- Target standard: keyboard operability and WCAG AA-oriented readable semantic controls.
- Keyboard/focus behavior: labelled controls, visible focus, Escape dismisses settings and focus returns to the trigger.
- Contrast/readability: reuse light/dark semantic tokens and existing density neutralizers.
- Screen-reader semantics: aria-invalid and aria-describedby on invalid inputs, polite atomic status updates, labelled settings panel and log disclosure.
- Reduced motion and sensory considerations: no animated theme switch; text accompanies state colors. System mode follows live OS appearance changes and can be restored after an explicit theme choice.

## Responsive behavior

- Supported breakpoints/devices: desktop, minimum application window 900 by 670; verify at minimum and 1280 by 800.
- Layout adaptations: endpoint and function/address fields take available width; summary text truncates; status text scrolls in its own fixed-height strip.
- Touch/hover differences: all actions available through visible controls, no hover-only essential information.

## Interaction states

- Loading: preserve busy disabling and readable action label.
- Empty: retain serial-port empty states and existing data monitor behavior.
- With no serial ports, disable the port dropdown and show its placeholder; keep scan available. Never open an empty floating menu or separate "No serial ports found" notice.
- Error: parameter validation and request/connection failures stay visible even with logs collapsed; no control or monitor displacement.
- Success: clear the corresponding operation failure after success; retain textual connection state.
- Disabled: connection parameters lock while connected/busy. Request action disabled while disconnected, busy or invalid.
- Offline/slow network: keep local data editing available and show transport errors without opening logs automatically.

## Content voice

- Tone: short, direct, technical English matching the existing application.
- Terminology: Connection, Request, Settings, Slave ID, Address, Count, Auto, Exec.
- Microcopy rules: include units; identify erroneous fields; preserve full backend failure detail in the status/log where applicable.

## Implementation constraints

- Framework/styling system: React 19, TypeScript, Tailwind v4 and existing shadcn primitives.
- Design-token constraints: no new palette or styling system, no vendored primitive edits.
- Performance constraints: leave gridContent, RegisterBlock callbacks/comparator and data format behavior intact.
- Compatibility constraints: no dependency, IPC, packaging or main-process changes.
- Test/screenshot expectations: combined typecheck, lint, production build; live renderer checks for validation stability, long errors, settings, log disclosure and both themes. Device behavior verified with the existing TCP simulator when available.

## Open questions

- None blocking. Assumption: retaining the existing English UI and using an in-app settings panel meets the requested settings subwindow option.
