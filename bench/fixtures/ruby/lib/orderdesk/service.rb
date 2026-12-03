require_relative 'pricing'
module OrderDesk
  class Service
    def initialize(repository)
      @repository = repository
    end
    def create(input)
      customer = input.fetch('customer')
      raise ArgumentError, 'Customer required' unless customer.is_a?(String) && !customer.strip.empty?
      total = Pricing.total_cents(input.fetch('lines'))
      @repository.create(customer.strip, total)
    end
    def list
      @repository.list
    end
  end
end
