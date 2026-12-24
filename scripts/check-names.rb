# Refuses a name that is two times in one object. Many parsers keep only the last one and say nothing.
#
#   ruby scripts/check-names.rb docs/api/openapi.yaml docs/api/README.md
#
# It reads YAML and JSON files, and the examples with ```json in Markdown. JSON is also YAML. It uses only
# the standard library of Ruby, which macOS has.
require "psych"

def look(node, place, wrong)
  if node.is_a?(Psych::Nodes::Mapping)
    node.children.each_slice(2).group_by { |key, _| key.respond_to?(:value) ? key.value : key.object_id }
        .each_value do |same|
      line = place + same.last[0].start_line + 1
      wrong << [line, same.last[0].value] if same.size > 1
    end
  end
  (node.children || []).each { |child| look(child, place, wrong) }
end

# Returns pairs of the number of lines before a text, and the text.
def texts(file)
  text = File.read(file, encoding: "UTF-8")
  return [[0, text]] unless file.end_with?(".md")
  found = []
  text.scan(/^[ ]*```json\n(.*?)^[ ]*```/m) { found << [$`.count("\n") + 1, $1] }
  abort "#{file}: no example with ```json" if found.empty?
  found
end

abort "usage: check-names.rb FILE..." if ARGV.empty?
failed = false
ARGV.each do |file|
  texts(file).each do |before, text|
    wrong = []
    begin
      look(Psych.parse_stream(text), before, wrong)
    rescue Psych::SyntaxError => error
      warn "#{file}:#{before + error.line}: #{error.problem}"
      failed = true
    end
    wrong.each { |line, name| warn "#{file}:#{line}: the name \"#{name}\" is here two times" }
    failed ||= !wrong.empty?
  end
end
exit(failed ? 1 : 0)
