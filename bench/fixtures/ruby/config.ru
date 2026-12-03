require_relative 'lib/orderdesk/repository'
require_relative 'lib/orderdesk/service'
require_relative 'lib/orderdesk/app'
run OrderDesk::App.new(OrderDesk::Service.new(OrderDesk::Repository.new(ENV.fetch('DATA_PATH', 'var/orders.json'))))
