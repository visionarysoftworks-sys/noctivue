/**
 * Prism grammar for Noctivue (`.nv`).
 *
 * Noctivue is colon-first: blocks are introduced with `:` and closed by a
 * dedent or `}`. The highlighter only needs to be visually useful, not
 * semantically exact.
 */
const Prism = globalThis.Prism;

const nv = {
  comment: [
    {
      pattern: /\/\/\/[^\n]*/,
      greedy: true,
      alias: 'doc-comment',
    },
    {
      pattern: /\/\/[^\n]*/,
      greedy: true,
    },
  ],

  string: {
    pattern: /"(?:\\.|[^"\\])*"/,
    greedy: true,
    inside: {
      interpolation: {
        pattern: /\{[^{}]*\}/,
        inside: {
          punctuation: /[{}]/,
          keyword: /\b(?:let|var|if|else|match|return|true|false|none)\b/,
          number: /\b\d[\d_]*(?:\.\d+)?\b/,
          operator: /\?\?|[+\-*/%<>=!]/,
        },
      },
    },
  },

  char: {
    pattern: /'(?:\\.|[^'\\])'/,
    greedy: true,
  },

  number: /\b\d[\d_]*(?:\.\d+)?\b/,

  boolean: /\b(?:true|false)\b/,

  keyword:
    /\b(?:let|var|if|else|for|in|while|loop|match|return|break|continue|import|export|as|async|await|struct|enum|trait|impl|fn|state|const)\b/,

  type: /\b[A-Z][A-Za-z0-9_]*\b/,

  function: {
    pattern: /\b[a-z_]\w*(?=\s*\()/,
    greedy: true,
  },

  annotation: {
    pattern: /@\w+/,
    alias: 'important',
  },

  operator: /->|\.\.=|\.\.|==|!=|<=|>=|&&|\|\||\?\?|[+\-*/%=<>!?]/,

  punctuation: /[{}[\];,():.]/,
};

// `nv` itself is not registered until the swizzle runs; guard so the module
// can also be imported directly in tests.
if (Prism && Prism.languages) {
  Prism.languages.nv = nv;
}
