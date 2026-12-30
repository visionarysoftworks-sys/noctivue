import type {SidebarsConfig} from '@docusaurus/plugin-content-docs';

const sidebars: SidebarsConfig = {
  docs: [
    'intro',
    {
      type: 'category',
      label: 'Getting started',
      collapsed: false,
      items: [
        'start/install',
        'start/hello-world',
        'start/first-project',
      ],
    },
    {
      type: 'category',
      label: 'Language',
      collapsed: false,
      items: [
        'language/writing-styles',
        'language/values-and-variables',
        'language/operators',
        'language/functions',
        'language/control-flow',
        'language/collections',
        'language/strings',
        'language/structs',
        'language/enums-and-match',
        'language/options-and-results',
        'language/modules',
        'language/generics-and-closures',
        'language/traits-and-impl',
        'language/pointers-and-unsafe',
        'language/statics-and-defer',
        'language/c-interop',
        'language/testing',
        'language/ui-dsl',
      ],
    },
    {
      type: 'category',
      label: 'Guides',
      collapsed: false,
      items: ['guides/program-that-grows'],
    },
    {
      type: 'category',
      label: 'Reference',
      collapsed: false,
      items: [
        'reference/syntax',
        'reference/cli',
        'reference/status',
        'reference/gaps',
      ],
    },
  ],
};

export default sidebars;
