require 'json'
require 'fileutils'
require 'thread'
module OrderDesk
  class Repository
    def initialize(path)
      @path = path
      @orders = File.exist?(path) ? JSON.parse(File.read(path)) : []
      @mutex = Mutex.new
    end
    def list
      @mutex.synchronize { @orders.reverse.map(&:dup) }
    end
    def create(customer, total)
      @mutex.synchronize do
        order = { 'id' => @orders.length + 1, 'customer' => customer, 'total_cents' => total }
        next_orders = @orders + [order]
        FileUtils.mkdir_p(File.dirname(@path))
        File.write(@path + '.tmp', JSON.generate(next_orders))
        File.rename(@path + '.tmp', @path)
        @orders = next_orders
        order.dup
      end
    end
  end
end
