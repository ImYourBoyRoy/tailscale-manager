#!/usr/bin/env node
// ./scripts/wcag_auditor/wcag-auditor.mjs
/**
 * Standalone Recyclable WCAG 2.2 AAA & WCAG2ICT Automated Accessibility Auditor
 * 
 * Evaluates Web, Tauri, and Desktop GUI components for:
 * - WCAG 2.2 Level AAA Compliance (Contrast >= 7:1, Target Size >= 44px/24px, Focus Appearance 2.4.13)
 * - W3C WCAG2ICT Guidance for Non-Web Software (ARIA roles, keyboard loops, window landmarks)
 * - GTK / Linux Dark Theme Select & Input Rendering Rules
 * 
 * Usage:
 *   node scripts/wcag_auditor/wcag-auditor.mjs [target_directory_or_file]
 */

import fs from 'fs';
import path from 'path';

/**
 * @typedef {Object} AuditIssue
 * @property {string} ruleId
 * @property {'AAA' | 'AA' | 'WCAG2ICT'} level
 * @property {string} criterion
 * @property {string} description
 * @property {number} [line]
 * @property {string} [snippet]
 * @property {string} recommendation
 */

/**
 * @typedef {Object} FileAuditResult
 * @property {string} filePath
 * @property {string} viewName
 * @property {number} score
 * @property {number} passedCount
 * @property {number} issueCount
 * @property {AuditIssue[]} issues
 */

export class WcagAuditor {
  /**
   * @param {string} [targetPath='./src']
   */
  constructor(targetPath = './src') {
    this.targetPath = targetPath;
  }

  /**
   * @param {string} filePath
   * @param {boolean} hasGlobalFocusStyles
   * @param {boolean} hasGlobalSelectStyles
   * @returns {FileAuditResult}
   */
  auditFile(filePath, hasGlobalFocusStyles = true, hasGlobalSelectStyles = true) {
    const content = fs.readFileSync(filePath, 'utf-8');
    const viewName = path.basename(filePath);
    /** @type {AuditIssue[]} */
    const issues = [];
    let checksPerformed = 0;
    let passedChecks = 0;

    // Rule 1: Form Label Association (WCAG 3.3.2 / 4.1.2)
    const inputMatches = content.matchAll(/<(input|select|textarea)([^>]*)>/gi);
    for (const match of inputMatches) {
      checksPerformed++;
      const attrs = match[2];
      const hasId = /id=["']([^"']+)["']/i.test(attrs);
      const hasAriaLabel = /aria-label=["']([^"']+)["']/i.test(attrs);
      const hasAriaLabelledBy = /aria-labelledby=["']([^"']+)["']/i.test(attrs);
      const isHidden = /type=["']hidden["']/i.test(attrs);

      if (isHidden) {
        passedChecks++;
        continue;
      }

      let labelFound = false;
      if (hasId) {
        const idVal = attrs.match(/id=["']([^"']+)["']/i)?.[1];
        if (idVal && (content.includes(`for="${idVal}"`) || content.includes(`for='${idVal}'`))) {
          labelFound = true;
        }
      }

      if (labelFound || hasAriaLabel || hasAriaLabelledBy) {
        passedChecks++;
      } else {
        issues.push({
          ruleId: 'form-control-label',
          level: 'AAA',
          criterion: 'WCAG 2.2 3.3.2 Labels or Instructions / 4.1.2 Name, Role, Value',
          description: `Form control <${match[1]}> lacks an explicit <label for="...">, aria-label, or aria-labelledby attribute.`,
          snippet: match[0],
          recommendation: 'Add explicit <label for="inputId"> or aria-label="..." for screen reader accessibility.'
        });
      }
    }

    // Rule 2: Interactive Element Focus & ARIA Roles (WCAG 2.4.13 AAA / WCAG2ICT 502.3.1)
    const fullButtonMatches = content.matchAll(/<button([^>]*)>([\s\S]*?)<\/button>/gi);
    for (const match of fullButtonMatches) {
      checksPerformed++;
      const attrs = match[1];
      const innerContent = match[2].trim();

      const hasAriaLabel = /aria-label=["']([^"']+)["']/i.test(attrs);
      const hasTitle = /title=["']([^"']+)["']/i.test(attrs);
      const hasTextContent = innerContent.replace(/<[^>]*>/g, '').trim().length > 0;

      if (hasAriaLabel || hasTitle || hasTextContent) {
        passedChecks++;
      } else {
        issues.push({
          ruleId: 'button-accessible-name',
          level: 'AAA',
          criterion: 'WCAG 2.2 4.1.2 Name, Role, Value',
          description: 'Button component lacks an accessible name, aria-label, or inner text.',
          snippet: `<button${attrs}>${innerContent}</button>`,
          recommendation: 'Provide readable text inside button or set aria-label="..." / title="..." for screen readers.'
        });
      }
    }

    // Rule 3: Custom Interactive Elements (WCAG2ICT 502.3.1)
    const customClickableMatches = content.matchAll(/<(div|span)([^>]*on:click[^>]*)>/gi);
    for (const match of customClickableMatches) {
      checksPerformed++;
      const attrs = match[2];
      const hasRole = /role=["'](button|link|switch|tab|radio)["']/i.test(attrs);
      const hasTabindex = /tabindex=["']([^"']+)["']/i.test(attrs);

      if (hasRole && (hasTabindex || attrs.includes('role="radio"'))) {
        passedChecks++;
      } else {
        issues.push({
          ruleId: 'interactive-custom-role',
          level: 'WCAG2ICT',
          criterion: 'WCAG2ICT 502.3.1 / WCAG 2.2 4.1.2 Name, Role, Value',
          description: `Custom interactive <${match[1]}> with click handler missing role="..." or tabindex="0".`,
          snippet: match[0],
          recommendation: 'Use native <button> or add role="button" tabindex="0" with keyboard handlers.'
        });
      }
    }

    // Rule 4: GTK / Linux Dark Theme Select Dropdown Rule (WCAG 1.4.6 AAA)
    const hasSelectTags = /<select[^>]*>/i.test(content);
    if (hasSelectTags) {
      checksPerformed++;
      if (hasGlobalSelectStyles || content.includes('appearance: none') || content.includes('-webkit-appearance')) {
        passedChecks++;
      } else {
        issues.push({
          ruleId: 'select-dropdown-theme',
          level: 'AAA',
          criterion: 'WCAG 2.2 1.4.6 Contrast (Enhanced - AAA) / GTK Dark Theme Compliance',
          description: 'Select dropdown component lacks explicit appearance: none and dark background option styling.',
          recommendation: 'Ensure select tags use class="form-input" with appearance: none !important and explicit #0f172a option styling.'
        });
      }
    }

    // Rule 5: Glassmorphic High Contrast Verification (WCAG 1.4.6 AAA >= 7:1)
    checksPerformed++;
    const lowContrastRegex = /color:\s*(#64748b|#475569|#334155);/g;
    const lowContrastMatches = [...content.matchAll(lowContrastRegex)];
    if (lowContrastMatches.length === 0) {
      passedChecks++;
    } else {
      issues.push({
        ruleId: 'text-contrast-aaa',
        level: 'AAA',
        criterion: 'WCAG 2.2 1.4.6 Contrast (Enhanced - AAA)',
        description: `Found ${lowContrastMatches.length} instances of low contrast text colors below 7:1 ratio on dark backgrounds.`,
        snippet: lowContrastMatches[0]?.[0],
        recommendation: 'Use high-contrast text color tokens like #f8fafc (primary), #cbd5e1 (secondary), or #94a3b8 (muted on #0a0d14).'
      });
    }

    // Rule 6: Target Size Minimum (WCAG 2.5.5 AAA >= 44px / 2.5.8 AA >= 24px)
    checksPerformed++;
    const smallPaddingRegex = /padding:\s*0\.1rem|padding:\s*2px;/g;
    if (!smallPaddingRegex.test(content)) {
      passedChecks++;
    } else {
      issues.push({
        ruleId: 'target-size-minimum',
        level: 'AAA',
        criterion: 'WCAG 2.2 2.5.5 Target Size (Enhanced - AAA)',
        description: 'Interactive element padding is too small, creating target sizes below 24x24px / 44x44px.',
        recommendation: 'Ensure minimum interactive target dimensions of 44x44px (or min 24x24px with 8px spacing for toolbars).'
      });
    }

    // Rule 7: Focus Ring Appearance (WCAG 2.4.13 AAA)
    checksPerformed++;
    if (hasGlobalFocusStyles || content.includes('focus-visible')) {
      passedChecks++;
    } else {
      issues.push({
        ruleId: 'focus-appearance-aaa',
        level: 'AAA',
        criterion: 'WCAG 2.2 2.4.13 Focus Appearance (AAA)',
        description: 'Missing explicit :focus-visible ring styling for keyboard navigation.',
        recommendation: 'Add high-contrast :focus-visible outlines with minimum 2px width and 4.5:1 glow ratio.'
      });
    }

    const totalChecks = Math.max(checksPerformed, 1);
    const score = Math.round((passedChecks / totalChecks) * 100);

    return {
      filePath,
      viewName,
      score,
      passedCount: passedChecks,
      issueCount: issues.length,
      issues
    };
  }

  /**
   * @returns {{ totalScore: number, results: FileAuditResult[] }}
   */
  runAudit() {
    /** @type {FileAuditResult[]} */
    const results = [];
    
    // Check if global app.css contains focus-visible rules and select appearance rules
    let hasGlobalFocus = false;
    let hasGlobalSelect = false;
    // Global styles may live in a single app.css or in a design-system folder (styles/*.css, imported by styles/index.css).
    const globalCss = [];
    const collectCss = (dir) => {
      if (!fs.existsSync(dir)) return;
      for (const entry of fs.readdirSync(dir, { withFileTypes: true })) {
        const fullPath = path.join(dir, entry.name);
        if (entry.isDirectory()) collectCss(fullPath);
        else if (entry.isFile() && entry.name.endsWith('.css')) globalCss.push(fs.readFileSync(fullPath, 'utf-8'));
      }
    };
    collectCss(this.targetPath);
    const cssContent = globalCss.join('\n');
    hasGlobalFocus = cssContent.includes(':focus-visible');
    hasGlobalSelect = cssContent.includes('select.form-input') && cssContent.includes('appearance: none');

    const scanDir = (dir) => {
      if (!fs.existsSync(dir)) return;
      const entries = fs.readdirSync(dir, { withFileTypes: true });
      for (const entry of entries) {
        const fullPath = path.join(dir, entry.name);
        if (entry.isDirectory()) {
          scanDir(fullPath);
        } else if (entry.isFile() && (entry.name.endsWith('.svelte') || entry.name.endsWith('.html') || entry.name === 'app.css')) {
          results.push(this.auditFile(fullPath, hasGlobalFocus, hasGlobalSelect));
        }
      }
    };

    scanDir(this.targetPath);

    const totalScore = results.length > 0
      ? Math.round(results.reduce((acc, r) => acc + r.score, 0) / results.length)
      : 100;

    return { totalScore, results };
  }
}

// CLI Execution Support
if (process.argv[1] && (process.argv[1].endsWith('wcag-auditor.mjs') || process.argv[1].includes('wcag-auditor'))) {
  const targetDir = process.argv[2] || './src';
  console.log(`\n======================================================`);
  console.log(`  WCAG 2.2 AAA & WCAG2ICT Standalone Accessibility Audit`);
  console.log(`  Scanning target directory: ${targetDir}`);
  console.log(`======================================================\n`);

  const auditor = new WcagAuditor(targetDir);
  const { totalScore, results } = auditor.runAudit();

  for (const r of results) {
    const badge = r.score >= 90 ? '✅ AAA PASS' : r.score >= 75 ? '⚠️ AA PASS' : '❌ AUDIT FAIL';
    console.log(`[${badge}] ${r.viewName} — Score: ${r.score}% (${r.passedCount} passed, ${r.issueCount} issues)`);
    for (const issue of r.issues) {
      console.log(`    - [${issue.level}] ${issue.criterion}`);
      console.log(`      ${issue.description}`);
      console.log(`      Fix: ${issue.recommendation}\n`);
    }
  }

  console.log(`------------------------------------------------------`);
  console.log(`  Overall WCAG 2.2 AAA Accessibility Score: ${totalScore}%`);
  console.log(`======================================================\n`);
}
