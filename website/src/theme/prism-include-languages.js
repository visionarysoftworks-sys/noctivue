import siteConfig from '@generated/docusaurus.config';

/**
 * Registers Noctivue (`nv`) with Prism, then loads the extra languages
 * requested in `themeConfig.prism.additionalLanguages`.
 *
 * This file swizzles `@theme/prism-include-languages` so `nv` fences are
 * highlighted without shipping a separate Prism build.
 */
export default function prismIncludeLanguages(PrismObject) {
  const {
    themeConfig: {prism},
  } = siteConfig;
  const {additionalLanguages} = prism;

  const PrismBefore = globalThis.Prism;
  globalThis.Prism = PrismObject;

  additionalLanguages.forEach((lang) => {
    if (lang === 'php') {
      // eslint-disable-next-line global-require
      require('prismjs/components/prism-markup-templating.js');
    }
    // eslint-disable-next-line global-require, import/no-dynamic-require
    require(`prismjs/components/prism-${lang}`);
  });

  // eslint-disable-next-line global-require
  require('./prism-noctivue');

  globalThis.Prism = PrismBefore;
  delete globalThis.Prism;
}
