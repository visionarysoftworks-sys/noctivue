import {themes as prismThemes} from 'prism-react-renderer';
import fs from 'node:fs';
import path from 'node:path';
import type {Config} from '@docusaurus/types';
import type * as Preset from '@docusaurus/preset-classic';

// This runs in Node.js - Don't use client-side code here (browser APIs, JSX...)

/**
 * Docusaurus asks git for each page's last-update date and throws when the
 * build directory is not inside a git worktree. Vercel CLI deployments upload
 * files without `.git`, so only request git dates when a worktree exists; the
 * footer (src/theme/DocItem/Footer) falls back to the build date otherwise.
 */
function hasGitWorktree(start: string): boolean {
  let dir = path.resolve(start);
  while (true) {
    if (fs.existsSync(path.join(dir, '.git'))) {
      return true;
    }
    const parent = path.dirname(dir);
    if (parent === dir) {
      return false;
    }
    dir = parent;
  }
}

// Vercel serves the site at the domain root; the GitHub Pages workflow
// overrides these (see .github/workflows/docs.yml) because Pages serves
// the site under /noctivue/.
const siteUrl = process.env.SITE_URL ?? 'https://noctivue-docs.netlify.app';
const baseUrl = process.env.BASE_URL ?? '/';

const config: Config = {
  title: 'Noctivue',
  tagline: 'Write it short. Write it all out. Same language.',
  favicon: 'img/favicon.png',

  // Future flags, see https://docusaurus.io/docs/api/docusaurus-config#future
  future: {
    v4: true,
  },

  url: siteUrl,
  baseUrl,

  customFields: {
    // Read by src/theme/DocItem/Footer. Git has no last-update date for a doc
    // that has never been committed, so the footer falls back to this. Noon
    // UTC is deliberate: LastUpdated formats in UTC, and noon cannot slip
    // into the previous or next day for any reader's timezone.
    docsBuildDate: (() => {
      const now = new Date();
      return Date.UTC(now.getFullYear(), now.getMonth(), now.getDate(), 12);
    })(),
  },

  // GitHub Pages deployment config.
  organizationName: 'visionarysoftworks-sys',
  projectName: 'noctivue',
  trailingSlash: false,

  onBrokenLinks: 'throw',

  i18n: {
    defaultLocale: 'en',
    locales: ['en'],
  },

  headTags: [
    {
      tagName: 'link',
      attributes: {rel: 'preconnect', href: 'https://fonts.googleapis.com'},
    },
    {
      tagName: 'link',
      attributes: {
        rel: 'preconnect',
        href: 'https://fonts.gstatic.com',
        crossorigin: 'anonymous',
      },
    },
    {
      tagName: 'link',
      attributes: {
        rel: 'stylesheet',
        href: 'https://fonts.googleapis.com/css2?family=Space+Grotesk:wght@400;500;600;700&family=IBM+Plex+Mono:wght@400;500&display=swap',
      },
    },
  ],

  presets: [
    [
      'classic',
      {
        docs: {
          sidebarPath: './sidebars.ts',
          editUrl:
            'https://github.com/visionarysoftworks-sys/noctivue/tree/main/website/',
          showLastUpdateTime: hasGitWorktree(process.cwd()),
        },
        blog: false,
        theme: {
          customCss: './src/css/custom.css',
        },
      } satisfies Preset.Options,
    ],
  ],

  themeConfig: {
    image: 'img/noctivue-social-card.png',
    metadata: [
      {
        name: 'keywords',
        content:
          'Noctivue, programming language, noct, language documentation, colon-first syntax',
      },
    ],
    colorMode: {
      defaultMode: 'dark',
      disableSwitch: false,
      respectPrefersColorScheme: true,
    },
    announcementBar: {
      id: 'pre-1.0',
      content:
        'Noctivue is pre-1.0. These docs teach the language this build <strong>actually runs</strong> — see <a href="' + baseUrl + 'docs/reference/status">Language status</a>.',
      backgroundColor: '#151327',
      textColor: '#e6e1ff',
      isCloseable: true,
    },
    navbar: {
      title: 'Noctivue',
      logo: {
        alt: 'Noctivue',
        src: 'img/logo.png',
      },
      hideOnScroll: true,
      items: [
        {
          type: 'docSidebar',
          sidebarId: 'docs',
          position: 'left',
          label: 'Docs',
        },
        {
          to: '/docs/language/writing-styles',
          position: 'left',
          label: 'Writing styles',
        },
        {
          to: '/docs/reference/syntax',
          position: 'left',
          label: 'Reference',
        },
        {
          href: 'https://github.com/visionarysoftworks-sys/noctivue',
          label: 'GitHub',
          position: 'right',
        },
      ],
    },
    footer: {
      style: 'dark',
      links: [
        {
          title: 'Learn',
          items: [
            {label: 'Getting started', to: '/docs/start/install'},
            {label: 'Writing styles', to: '/docs/language/writing-styles'},
            {label: 'A program that grows', to: '/docs/guides/program-that-grows'},
          ],
        },
        {
          title: 'Reference',
          items: [
            {label: 'Syntax cheat sheet', to: '/docs/reference/syntax'},
            {label: 'CLI', to: '/docs/reference/cli'},
            {label: 'Language status', to: '/docs/reference/status'},
          ],
        },
        {
          title: 'Project',
          items: [
            {
              label: 'GitHub',
              href: 'https://github.com/visionarysoftworks-sys/noctivue',
            },
            {
              label: 'Issues',
              href: 'https://github.com/visionarysoftworks-sys/noctivue/issues',
            },
            {
              label: 'Releases',
              href: 'https://github.com/visionarysoftworks-sys/noctivue/releases',
            },
          ],
        },
      ],
      copyright: `Copyright © ${new Date().getFullYear()} Noctivue. Built with Docusaurus.`,
    },
    prism: {
      theme: prismThemes.github,
      darkTheme: prismThemes.oneDark,
      additionalLanguages: ['bash', 'json', 'toml'],
    },
  } satisfies Preset.ThemeConfig,
};

export default config;
