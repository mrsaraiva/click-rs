'use strict';

const click = require('..');

const greet = new click.CommandBuilder('greet')
  .configure({ help: 'Greet somebody.', shortHelp: 'Greet.', optionsMetavar: 'FLAGS' })
  .boolOption('--loud', { help: 'Use uppercase output.' })
  .stringArgument('name', { help: 'Name to greet.', required: true })
  .callback((context) => {
    context.stdout('hello');
    context.stderr('trace');
    context.stdout('\n');
    return 'done';
  })
  .finish();
const root = new click.GroupBuilder('demo')
  .configure({ help: 'Canonical Click Node demo.', subcommandMetavar: 'ACTION' })
  .command(greet, { name: 'greet', aliases: ['hi'] })
  .finish();
const result = root.invoke({ programName: 'demo', argv: ['hi', '--loud', 'Ada'], env: {}, cwd: '/' });
process.stdout.write(result.combined());
const value = result.value();
process.stdout.write(`result=${value.read()} id=${result.id}\n`);
value.close(); result.close(); root.close(); greet.close();
