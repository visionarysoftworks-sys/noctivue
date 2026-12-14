# Noctivue documentation site

The official, learner-facing documentation for Noctivue, built with
[Docusaurus](https://docusaurus.io/).

The site is published at
<https://visionarysoftworks-sys.github.io/noctivue/>.

## Local development

```bash
cd website
npm install
npm run start
```

`npm run start` serves the site at <http://localhost:3000/noctivue/> with live
reload.

## Build

```bash
cd website
npm run typecheck
npm run build
```

The static output lands in `website/build/`. Serve it locally with:

```bash
npm run serve
```

## Where things live

```text
website/
├── docs/
│   ├── intro.md                  # what Noctivue is, and the docs map
│   ├── start/                    # install, hello world, first project
│   ├── language/                 # the language, from writing styles inward
│   ├── guides/                   # staged, runnable programs
│   └── reference/                # cheat sheet, CLI, language status
├── sidebars.ts                   # sidebar order; doc ids match file paths
├── docusaurus.config.ts          # site identity, navbar, footer, Prism
├── src/pages/index.tsx           # landing page
├── src/theme/prism-noctivue.js   # `nv` syntax highlighting
└── static/img/                   # logo, favicon, social card
```

To add a page, create the Markdown file and add its id (the path without
`.md`) to `sidebars.ts`.

### Last-updated dates

Doc pages show a "Last updated" line. It comes from git history when the page
is committed. New, uncommitted pages fall back to the build date, so the line is
never empty or stale (see `src/theme/DocItem/Footer/index.tsx`).

## Writing rules

These docs have one non-negotiable rule: **every example must run on the
current build.**

1. **Verify first.** Run the snippet with `./target/debug/noct run <file>` (or
   `target/release/noct`) before adding it to a page.
2. **Show the output.** Every runnable block is followed by the output it
   produces.
3. **Label gaps.** If a feature parses but does not work, describe the gap and
   the workaround, and list it on
   [Language status](/docs/reference/status). Do not teach the gap as if it
   worked.
4. **Teach the ladder.** When a construct supports it, show the minimal,
   compact, and expanded forms. Prefer the expanded form in explanations and
   mention the denser form as a deliberate choice.
5. **Keep the build clean.** `npm run build` must pass with no broken links.

On Windows, write `.nv` files as UTF-8 **without** a BOM. PowerShell's
`Set-Content -Encoding utf8` adds one, and the lexer rejects it.

## Checking examples

`scripts/check-examples.cjs` extracts every fenced `nv` block that is a
complete program (`main`) and runs it with the `noct` binary, so a doc example
cannot drift from the build:

```bash
# from website/
NOCT_BIN=../target/debug/noct npm run check-examples
```

On Windows PowerShell:

```powershell
$env:NOCT_BIN = "..\target\debug\noct.exe"
npm run check-examples
```

Import examples are skipped because they need a project layout, and the
deliberately failing assertion is skipped too. Both are checked by hand.

## Deployment

The live site is hosted on Netlify:

**https://noctivue-docs.netlify.app**

Deploy a new production build from `website/`:

```bash
npm run build
netlify deploy --prod --dir build
```

`url` and `baseUrl` are read from `SITE_URL` / `BASE_URL` environment variables
in `docusaurus.config.ts`. The defaults are the Netlify root deployment; the
GitHub Pages workflow sets `BASE_URL=/noctivue/` because Pages serves this
repository under a subpath.

`.github/workflows/docs.yml` can still publish to GitHub Pages on every push to
`main` that touches `website/`, if Pages is enabled for the repository.

Note: Vercel deployments are also configured (`vercel deploy --prod --yes`),
but `*.vercel.app` is blocked on some networks, including the development
machine this site was set up from, so Netlify is the reachable host.
