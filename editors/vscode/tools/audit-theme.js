#!/usr/bin/env node
// Theme coverage audit for the Noctivue VS Code extension.
//
// Enumerates every TextMate scope the shipped grammars can emit, then checks
// that a theme (the bundled Noctivue Dark by default) has a rule for each one.
// A rule matches a scope when every dot-segment of the rule scope equals the
// corresponding leading segment of the token scope, which is how VS Code
// resolves token colors; `include` chains are followed the same way.
//
// Usage: node tools/audit-theme.js [theme.json ...]
//        (no arguments audits themes/noctivue-dark-color-theme.json)
//
// Exit code 1 lists the uncovered scopes; 0 means every scope is covered.
// No dependencies: plain Node fs/path.
'use strict';

const fs = require('fs');
const path = require('path');

const EXTENSION_ROOT = path.resolve(__dirname, '..');
const DEFAULT_THEME = path.join(EXTENSION_ROOT, 'themes', 'noctivue-dark-color-theme.json');
const GRAMMAR_DIR = path.join(EXTENSION_ROOT, 'syntaxes');

// ---------------------------------------------------------------------------
// Grammar scopes
// ---------------------------------------------------------------------------

/** Every grammar JSON shipped under syntaxes/. */
function grammarFiles() {
  return fs
    .readdirSync(GRAMMAR_DIR)
    .filter((entry) => entry.endsWith('.tmLanguage.json'))
    .sort()
    .map((entry) => path.join(GRAMMAR_DIR, entry));
}

/**
 * Collect scope names from one grammar.
 *
 * A scope is any `name` value that looks like a TextMate scope (contains a
 * dot, no whitespace). This deliberately does not resolve `include` chains:
 * the scope strings live on the pattern objects themselves, wherever they are
 * referenced from, so a plain recursive walk sees all of them. The grammar's
 * own top-level display name ("Noctivue") has no dot and is ignored.
 */
function scopesOf(grammarPath, into) {
  const grammar = JSON.parse(fs.readFileSync(grammarPath, 'utf8'));
  const walk = (value) => {
    if (Array.isArray(value)) {
      value.forEach(walk);
    } else if (value && typeof value === 'object') {
      if (typeof value.name === 'string' && /\S/.test(value.name) && value.name.includes('.')) {
        into.add(value.name.trim());
      }
      Object.values(value).forEach(walk);
    }
  };
  walk(grammar);
}

function allGrammarScopes() {
  const scopes = new Set();
  for (const file of grammarFiles()) {
    scopesOf(file, scopes);
  }
  return [...scopes].sort();
}

// ---------------------------------------------------------------------------
// Theme rules
// ---------------------------------------------------------------------------

/**
 * Flatten a theme (and its `include` chain) into {scope, foreground} rules.
 *
 * `tokenColors` scopes may be a single string or an array; comma-separated
 * strings are split as VS Code does. Rules without a foreground color are
 * kept as "no color" entries and never count as coverage.
 */
function themeRules(themePath, seen = new Set()) {
  const resolved = path.resolve(themePath);
  const key = resolved.toLowerCase();
  if (seen.has(key)) {
    return [];
  }
  seen.add(key);

  const theme = JSON.parse(fs.readFileSync(resolved, 'utf8'));
  const rules = [];
  if (typeof theme.include === 'string') {
    const included = path.resolve(path.dirname(resolved), theme.include.replace(/^\.\//, ''));
    rules.push(...themeRules(included, seen));
  }
  for (const entry of theme.tokenColors || []) {
    if (!entry || !entry.scope) {
      continue;
    }
    const foreground = entry.settings && entry.settings.foreground;
    const scopes = Array.isArray(entry.scope) ? entry.scope : String(entry.scope).split(',');
    for (const scope of scopes) {
      const trimmed = scope.trim();
      if (trimmed) {
        rules.push({ scope: trimmed, foreground });
      }
    }
  }
  return rules;
}

// ---------------------------------------------------------------------------
// Matching
// ---------------------------------------------------------------------------

/** Prefix-segment match, as VS Code resolves token colors. */
function matches(ruleScope, tokenScope) {
  const rule = ruleScope.split('.');
  const token = tokenScope.split('.');
  if (rule.length > token.length) {
    return false;
  }
  return rule.every((segment, index) => segment === token[index]);
}

/** Longest matching rule with a foreground color, or null. */
function bestRule(rules, tokenScope) {
  let best = null;
  for (const rule of rules) {
    if (!rule.foreground || !matches(rule.scope, tokenScope)) {
      continue;
    }
    if (!best || rule.scope.length > best.scope.length) {
      best = rule;
    }
  }
  return best;
}

// ---------------------------------------------------------------------------
// Main
// ---------------------------------------------------------------------------

const themePaths = process.argv.slice(2);
if (themePaths.length === 0) {
  themePaths.push(DEFAULT_THEME);
}

const scopes = allGrammarScopes();
console.log(`Auditing ${scopes.length} scopes from ${grammarFiles().length} grammars:`);
for (const file of grammarFiles()) {
  console.log(`  ${path.relative(EXTENSION_ROOT, file)}`);
}
console.log('');

let failed = false;
for (const themePath of themePaths) {
  const rules = themeRules(themePath);
  const uncovered = [];
  console.log(`=== ${path.relative(EXTENSION_ROOT, path.resolve(themePath))} (${rules.length} rules) ===`);
  for (const scope of scopes) {
    const best = bestRule(rules, scope);
    if (best) {
      console.log(`  OK   ${scope}  <-  ${best.scope} (${best.foreground})`);
    } else {
      uncovered.push(scope);
      console.log(`  MISS ${scope}  (falls back to editor.foreground)`);
    }
  }
  if (uncovered.length > 0) {
    failed = true;
    console.log(`\n${uncovered.length} UNCOVERED SCOPES:`);
    for (const scope of uncovered) {
      console.log(`  - ${scope}`);
    }
  } else {
    console.log('\nALL COVERED');
  }
  console.log('');
}

process.exit(failed ? 1 : 0);
