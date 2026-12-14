import type {CSSProperties, ReactNode} from 'react';
import Link from '@docusaurus/Link';
import useDocusaurusContext from '@docusaurus/useDocusaurusContext';
import Layout from '@theme/Layout';
import Heading from '@theme/Heading';

import styles from './index.module.css';

type Size = {
  label: string;
  note: string;
  lines: ReactNode;
};

const SIZES: Size[] = [
  {
    label: 'one line',
    note: 'Prototype, scratchpad, one clear action.',
    lines: <code className={styles.codeLine}>main(): print("Hello, Noctivue!")</code>,
  },
  {
    label: 'compact',
    note: 'A function, a guard, a small idea on one line.',
    lines: (
      <>
        <code className={styles.codeLine}>
          <span className={styles.kw}>fn</span> greet(name: String) -&gt; String:{' '}
          <span className={styles.str}>"Hello, {'{name}'}!"</span>
        </code>
        <code className={styles.codeLine}>
          main(): print(greet(<span className={styles.str}>"Noctivue"</span>))
        </code>
      </>
    ),
  },
  {
    label: 'expanded',
    note: 'The same program with room for names and comments.',
    lines: (
      <>
        <code className={styles.codeLine}>
          <span className={styles.comment}>//! Greet the reader.</span>
        </code>
        <code className={styles.codeLine}>
          <span className={styles.kw}>fn</span> greeting(name: String) -&gt; String:
        </code>
        <code className={styles.codeLine}>
          {'    '}
          <span className={styles.str}>"Hello, {'{name}'}!"</span>
        </code>
        <code className={styles.codeLine}>&nbsp;</code>
        <code className={styles.codeLine}>main():</code>
        <code className={styles.codeLine}>
          {'    '}
          <span className={styles.kw}>let</span> message = greeting(
          <span className={styles.str}>"Noctivue"</span>)
        </code>
        <code className={styles.codeLine}>
          {'    '}println(message)
        </code>
      </>
    ),
  },
];

const FEATURES = [
  {
    index: '01',
    title: 'Three sizes, one AST',
    body: (
      <>
        The constructs that gain from it can be minimal, compact, or expanded.
        You choose how much ceremony an idea deserves — not the language. The
        formatter can move between forms without changing meaning.
      </>
    ),
  },
  {
    index: '02',
    title: 'Colon-first structure',
    body: (
      <>
        A colon opens a block. Indentation expresses hierarchy, and braces work
        too when you want them. Declarations read like the thing they describe.
      </>
    ),
  },
  {
    index: '03',
    title: 'Built in the open',
    body: (
      <>
        Noctivue is pre-1.0 and moving toward a large standard library. These
        docs are honest about what runs today, and a status page tracks what is
        still landing.
      </>
    ),
  },
];

function Hero(): ReactNode {
  const {siteConfig} = useDocusaurusContext();
  return (
    <header className={styles.hero}>
      <div className={styles.heroGlow} aria-hidden="true" />
      <div className={`container ${styles.heroGrid}`}>
        <div className={styles.heroCopy}>
          <p className={styles.eyebrow}>
            <span className={styles.dot} /> pre-1.0 · language docs
          </p>
          <Heading as="h1" className={styles.title}>
            Code that fits
            <br />
            the thought.
          </Heading>
          <p className={styles.tagline}>{siteConfig.tagline}</p>
          <p className={styles.lede}>
            Noctivue is a general-purpose language with colon-first blocks.
            Write a whole program on one line, or spell every name out. Both are
            the same language.
          </p>
          <div className={styles.buttons}>
            <Link className={`button button--primary button--lg ${styles.primary}`} to="/docs/intro">
              Start learning
            </Link>
            <Link
              className={`button button--outline button--lg ${styles.secondary}`}
              to="/docs/language/writing-styles">
              See the three styles
            </Link>
          </div>
          <p className={styles.heroFootnote}>
            New here? Read <Link to="/docs/guides/program-that-grows">A program that grows</Link> to
            build one small app from one line to many modules.
          </p>
        </div>

        <div className={styles.stack} aria-label="The same greeting written three ways">
          {SIZES.map((size, i) => (
            <article
              key={size.label}
              className={styles.card}
              style={{'--delay': `${i * 70}ms`} as CSSProperties}>
              <div className={styles.cardHead}>
                <span className={styles.cardLabel}>{size.label}</span>
                <span className={styles.cardNote}>{size.note}</span>
              </div>
              <div className={styles.cardBody}>{size.lines}</div>
            </article>
          ))}
        </div>
      </div>
    </header>
  );
}

function Features(): ReactNode {
  return (
    <section className={styles.features}>
      <div className="container">
        <div className={styles.featureGrid}>
          {FEATURES.map((feature) => (
            <article key={feature.index} className={styles.feature}>
              <span className={styles.featureIndex}>{feature.index}</span>
              <Heading as="h3" className={styles.featureTitle}>
                {feature.title}
              </Heading>
              <p className={styles.featureBody}>{feature.body}</p>
            </article>
          ))}
        </div>
      </div>
    </section>
  );
}

function Glance(): ReactNode {
  return (
    <section className={styles.glance}>
      <div className={`container ${styles.glanceInner}`}>
        <div>
          <p className={styles.eyebrow}>A small language, taken seriously</p>
          <Heading as="h2" className={styles.glanceTitle}>
            Start with the words you already know.
          </Heading>
          <p className={styles.glanceBody}>
            Values, functions, lists, structs, enums, matching, and error
            handling. Then split the program into modules when one file stops
            being enough.
          </p>
          <Link className={styles.textLink} to="/docs/language/values-and-variables">
            Begin the language tour →
          </Link>
        </div>
        <div className={styles.codePanel}>
          <code className={styles.codeLine}>
            <span className={styles.kw}>enum</span> Shape:
          </code>
          <code className={styles.codeLine}>{'    '}Circle(Float)</code>
          <code className={styles.codeLine}>{'    '}Square(Float)</code>
          <code className={styles.codeLine}>&nbsp;</code>
          <code className={styles.codeLine}>
            <span className={styles.kw}>fn</span> area(s: Shape) -&gt; Float:
          </code>
          <code className={styles.codeLine}>{'    '}match s:</code>
          <code className={styles.codeLine}>
            {'        '}Circle(r): 3.0 * r * r
          </code>
          <code className={styles.codeLine}>
            {'        '}Square(a): a * a
          </code>
          <code className={styles.codeLine}>&nbsp;</code>
          <code className={styles.codeLine}>main():</code>
          <code className={styles.codeLine}>
            {'    '}print(<span className={styles.str}>"&#123;area(Circle(2.0))&#125;"</span>)
          </code>
        </div>
      </div>
    </section>
  );
}

export default function Home(): ReactNode {
  return (
    <Layout
      title="Noctivue"
      description="Official Noctivue language documentation. Learn the colon-first language you can write in one line or fully spelled out.">
      <Hero />
      <main>
        <Features />
        <Glance />
        <section className={styles.cta}>
          <div className="container">
            <Heading as="h2" className={styles.ctaTitle}>
              Read the docs that match the build.
            </Heading>
            <p className={styles.ctaBody}>
              Every example here is checked against the current interpreter. If
              something is still landing, it is labelled instead of taught as if
              it already works.
            </p>
            <div className={styles.buttons}>
              <Link className={`button button--primary button--lg ${styles.primary}`} to="/docs/start/install">
                Install and run
              </Link>
              <Link className={`button button--outline button--lg ${styles.secondary}`} to="/docs/reference/status">
                What works today
              </Link>
            </div>
          </div>
        </section>
      </main>
    </Layout>
  );
}
