import type { SchemaDiagram } from './types';
import { tableStats, relationId } from './layout';

const entityId = (schema: string, table: string) =>
  `${schema}__${table}`.replace(/[^A-Za-z0-9_]/g, '_');
const attributeType = (type: string) => type.replace(/[^A-Za-z0-9_]+/g, '_').replace(/_+$/, '') || 'unknown';

/** Mermaid `erDiagram` source, renderable on GitHub, GitLab, Notion, and mermaid.live. */
export function toMermaid(diagram: SchemaDiagram) {
  const stats = tableStats(diagram);
  const lines = ['erDiagram'];
  for (const table of diagram.tables) {
    const id = relationId(table.schema, table.name);
    const foreignKeys = stats.get(id)?.foreignKeyColumns ?? new Set<string>();
    lines.push(`  ${entityId(table.schema, table.name)}["${table.schema}.${table.name}"] {`);
    for (const column of table.columns) {
      const keys = [
        column.primary_key ? 'PK' : '',
        foreignKeys.has(column.name) ? 'FK' : '',
        column.unique && !column.primary_key ? 'UK' : '',
      ].filter(Boolean);
      lines.push(
        `    ${attributeType(column.data_type)} ${column.name.replace(/[^A-Za-z0-9_]/g, '_')}${
          keys.length ? ` ${keys.join(', ')}` : ''
        }`,
      );
    }
    lines.push('  }');
  }
  for (const relationship of diagram.relationships) {
    const parentSide = relationship.source_optional ? '|o' : '||';
    const childSide = relationship.source_unique ? 'o|' : 'o{';
    lines.push(
      `  ${entityId(relationship.target_schema, relationship.target_table)} ${parentSide}--${childSide} ${entityId(
        relationship.source_schema,
        relationship.source_table,
      )} : "${relationship.source_columns.join(', ')}"`,
    );
  }
  return `${lines.join('\n')}\n`;
}

export function download(filename: string, contents: string, type: string) {
  const url = URL.createObjectURL(new Blob([contents], { type }));
  const link = document.createElement('a');
  link.href = url;
  link.download = filename;
  link.click();
  window.setTimeout(() => URL.revokeObjectURL(url), 1000);
}

export async function copyText(text: string) {
  try {
    await navigator.clipboard.writeText(text);
    return true;
  } catch {
    const area = document.createElement('textarea');
    area.value = text;
    document.body.append(area);
    area.select();
    const copied = document.execCommand('copy');
    area.remove();
    return copied;
  }
}

export function quoteIdentifier(identifier: string) {
  return /^[a-z_][a-z0-9_$]*$/.test(identifier) ? identifier : `"${identifier.replace(/"/g, '""')}"`;
}
